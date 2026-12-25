//! Synthesis: a page's typed regions turned into the document structure an editable copy is
//! built from.
//!
//! [`crate::page_layout`] answers what each block of the page is; synthesis answers what the
//! document's paragraphs are: their kind (body text, a numbered item, a point label, a heading,
//! a caption, a signature, an exhibit label, a running header) and their text — with a typed
//! list number stripped, so a writer can make a real numbered list instead of printing `1.`.
//!
//! Geometry is carried from the lines, in their own pixels: an indent is a distance from the
//! page's body margin, and a line spacing is a multiple of the line's height, so both survive a
//! change of resolution.
//!
//! The rules are deterministic; the reference implementation scores some of these decisions with
//! trained models, and ours are rules instead:
//!
//! - a line opening `1. ` is a numbered item, and the typed prefix is stripped;
//! - `POINT II` opens a point, and the all-caps line after it is that point's heading; point
//!   headings are lettered A, B, C … as siblings of one list, not one list per heading;
//! - an all-caps line at least 1.2 times the body's line height (`HEADING_SCALE`), centred in
//!   the text column, is a section heading, and adjacent heading lines of one size are one
//!   heading (a heading that wrapped);
//! - a line carrying `Dated:`, `Sworn to` or `By:` is a signature, and an `Exhibit A` label is
//!   an exhibit; a header or footer region is a header/footer block and a caption region is a
//!   caption;
//! - a paragraph whose lines all start with a number is several list items, not one: a numbered
//!   line never merges into the item above it, and an item only absorbs lines that do not
//!   number.
//!
//! Reading order is the regions' own [`Region::order`]. A caller that wants one lettered list
//! across a document passes the document's regions in order, so the letters run on.

use crate::Line;
use crate::page_layout::{COLUMN_OVERLAP, Region, RegionKind, is_exhibit_label, is_list_item, is_signature_line};

/// The decimal numbering definition a [`ParagraphKind::Numbered`] item uses: arabic numerals
/// (1, 2, 3 …), which is how legal documents number their paragraphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Decimal;

/// What a synthesized paragraph is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParagraphKind {
    /// Flowing body text: the default for everything no other rule claims.
    Body,
    /// A numbered list item in the [`Decimal`] scheme; its number is on [`Paragraph::number`].
    Numbered(Decimal),
    /// A point's label (`POINT II`), which opens the point whose heading follows it.
    PointLabel,
    /// A point's heading, lettered as one sibling list across the paragraphs given (A, B, C …).
    PointHeading { letter: char },
    /// A section heading; `level` is its document level (2 is the legal exemplars' Heading 2).
    SectionHeading { level: u8 },
    /// The party/caption block at the top of a legal page.
    Caption,
    /// A line of a caption set in two columns: an exporter writes the columns as the cells of a
    /// table.
    CaptionColumn,
    /// A signature block: a `Dated:`, `Sworn to` or `By:` line.
    Signature,
    /// An exhibit label, or the region an exhibit label heads.
    Exhibit,
    /// A running header or footer.
    HeaderFooterBlock,
}

/// One paragraph of the synthesized document.
#[derive(Clone, Debug, PartialEq)]
pub struct Paragraph {
    pub kind: ParagraphKind,
    /// The paragraph's text: its lines joined, a numbered item's typed prefix removed.
    pub text: String,
    /// A numbered item's number; `None` for every other kind.
    pub number: Option<u32>,
    /// Whether the paragraph is set in bold. A recogniser reports no font weight, so this is the
    /// emphasis the kind implies: headings and point labels are bold (the capitals and the size
    /// are what the reading can see of it), everything else is not.
    pub bold: bool,
    /// The paragraph's left edge as a distance from the page's body margin, in the lines' pixels.
    pub indent_left: f32,
    /// The first line's extra indent on top of [`Paragraph::indent_left`]; negative for a
    /// hanging indent (a list marker outdented from the wrapped text).
    pub indent_first: f32,
    /// The distance between the paragraph's line tops divided by its line height: 1.0 is single
    /// spacing and 2.0 double. A one-line paragraph reports 1.0, the spacing it cannot show.
    pub line_spacing: f32,
    /// Whether the paragraph is centred in the text column: set for the headings and point
    /// labels that stand there, which court papers centre, and for nothing else.
    pub centred: bool,
    /// Whether, in a caption, the reading decided that the line before the paragraph's first one is
    /// not continued by it: where the lines are judged ([`continues`]), by that answer, and where
    /// they are not (a line that opens with capitals), only by the next word having had room in the
    /// line's own column. A caller that otherwise keeps a caption's block whole cuts it there.
    pub decided_break: bool,
}

/// A heading's line height relative to the body's: at least this much taller, which is the
/// reference behaviour's "bigger than body text" test (1.2).
const HEADING_SCALE: f32 = 1.2;

/// Two lines are set in one size when their heights agree within 5 % of their mean — the
/// reference behaviour's `|h1 − h2| × 40 ≤ h1 + h2`.
const HEIGHT_AGREEMENT: f32 = 40.0;

/// A line is centred when its centre is within this share of the text column's width from the
/// column's centre.
const CENTRE_SHARE: f32 = 0.10;

/// A line ending more than this many line heights before the column's right edge ends its
/// paragraph: the next line opens a new one.
const SHORT_LINE: f32 = 0.75;

/// Lines more than this many line heights apart are separate paragraphs even when their kinds
/// would merge (a blank line between them).
const LINE_GAP: f32 = 1.2;

/// Lines whose tops are no more than this many of the page's own line pitches apart are one
/// paragraph's: a double-spaced page is a pitch of two lines, and the blank line of a
/// single-spaced one doubles its pitch, so the page's own spacing, not a fixed gap, says whether
/// a line is set apart.
const PITCH_SHARE: f32 = 1.4;

/// A centred line is a title, and not a sentence set in the middle, when it has at most this many
/// words and is narrower than [`TITLE_WIDTH`] of the column.
const TITLE_WORDS: usize = 14;

/// A line that starts this many of its heights to the right of the line before it opens a
/// paragraph (a first-line indent), unless that line opens a list item whose wrapped lines hang.
const PARAGRAPH_INDENT: f32 = 1.5;

/// A line may go left of the line before it by this many of its heights (a tab stop, about half an
/// inch) as a return from a first-line indent wherever it lands; by more, up to [`MAX_INDENT`] (about
/// an inch and a half), only to the column's left edge or one its following lines share.
const MODEST_INDENT: f32 = 3.5;
const MAX_INDENT: f32 = 8.0;
const TITLE_WIDTH: f32 = 0.7;

/// TEMPORARY diagnostic: whether `PDFCRAFT_TRACE_CONTINUES=1` was set, read once.
pub fn trace_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PDFCRAFT_TRACE_CONTINUES").is_some_and(|value| value.to_str() == Some("1")))
}

static TRACE_PAGE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// TEMPORARY diagnostic: the page (from 1) the lines that follow are about.
pub fn trace_page(index: usize) {
    TRACE_PAGE.store(index.saturating_add(1), std::sync::atomic::Ordering::Relaxed);
}

/// TEMPORARY diagnostic: one line on stderr, when the switch is on.
pub fn trace_line(line: std::fmt::Arguments<'_>) {
    if trace_on() {
        use std::io::Write as _;
        let page = TRACE_PAGE.load(std::sync::atomic::Ordering::Relaxed);
        // A diagnostic that cannot be written is dropped.
        writeln!(std::io::stderr(), "TRACE p{page} {line}").ok();
    }
}

/// Synthesizes `regions` — one page's, or a document's in reading order — into paragraphs.
pub fn synthesize(regions: &[Region]) -> Vec<Paragraph> {
    synthesize_with_rects(regions).into_iter().map(|(paragraph, _)| paragraph).collect()
}

/// [`synthesize`], with each paragraph's source region's box. Every paragraph comes from
/// exactly one region (flowing merges lines within a region, never across regions), so the
/// box is exact — an exporter need not guess geometry by zipping indices, which scrambles
/// reading order as soon as two regions merge or split.
pub fn synthesize_with_rects(regions: &[Region]) -> Vec<(Paragraph, crate::page_layout::Rect)> {
    synthesize_with_lines(regions).into_iter().map(|(paragraph, rect, _)| (paragraph, rect)).collect()
}

/// [`synthesize_with_rects`], with the box of each line the paragraph was made from, in the
/// paragraph's own order. A caller whose input is not whole lines of its own (the runs of a text
/// PDF, several to a line) finds which paragraph a line belongs to by the line's box.
pub fn synthesize_with_lines(regions: &[Region]) -> Vec<(Paragraph, crate::page_layout::Rect, Vec<crate::page_layout::Rect>)> {
    synthesize_with_edges(regions, &[])
}

/// [`synthesize_with_lines`] for one page of a document whose pages share the right edges
/// `document_edges` (in this page's units): a page can mix paragraphs with right indents of their
/// own, and a block set to the document's margin is measured against it though the page's own lines
/// run past it.
pub fn synthesize_with_edges(
    regions: &[Region],
    document_edges: &[f32],
) -> Vec<(Paragraph, crate::page_layout::Rect, Vec<crate::page_layout::Rect>)> {
    let mut ordered: Vec<&Region> = regions.iter().collect();
    ordered.sort_by_key(|region| region.order);
    let mut lines: Vec<Vec<Placed>> = ordered.iter().map(|region| placed_lines(&region.lines)).collect();
    let mut frame = Frame::of(&ordered, &lines);
    frame.document_edges = document_edges.to_vec();
    mark_page_lines(&ordered, &mut lines, &frame);
    trace::frame(&frame);
    let mut builder = Builder {
        frame: &frame,
        rect: crate::page_layout::Rect::new(0.0, 0.0, 0.0, 0.0),
        out: Vec::new(),
        rects: Vec::new(),
        members: Vec::new(),
        after_point_label: false,
        sections: Vec::new(),
    };
    // Flowing text is grouped across region boundaries: layout splits regions on gutters and
    // width changes, and treating each as its own paragraph shatters wrapped body text into
    // one-line fragments. Block regions (headers, captions, signatures, exhibits) still end the
    // flowing run before them.
    let mut pending: Vec<Placed> = Vec::new();
    let mut pending_rect: Option<crate::page_layout::Rect> = None;
    for (region, placed) in ordered.iter().zip(&lines) {
        if block_kind(region.kind).is_some() {
            if !pending.is_empty() {
                builder.rect = pending_rect.take().unwrap_or(region.rect);
                mark_blank_lines(&mut pending, &frame);
                mark_shared_edges(&mut pending, &frame);
                builder.flowing(&pending);
                pending.clear();
            }
            builder.rect = region.rect;
            builder.add_region(region.kind, placed);
        } else {
            pending.extend(placed.iter().cloned());
            pending_rect = Some(match pending_rect {
                Some(rect) => rect.union(region.rect),
                None => region.rect,
            });
        }
    }
    if !pending.is_empty() {
        if let Some(rect) = pending_rect {
            builder.rect = rect;
        }
        mark_blank_lines(&mut pending, &frame);
        mark_shared_edges(&mut pending, &frame);
        builder.flowing(&pending);
    }
    let mut paragraphs = builder.out;
    assign_levels(&mut paragraphs, &builder.sections);
    letter_points(&mut paragraphs);
    paragraphs.into_iter().zip(builder.rects).zip(builder.members).map(|((paragraph, rect), lines)| (paragraph, rect, lines)).collect()
}

/// One line of a page: its text and the box its words occupy.
#[derive(Clone, Debug, PartialEq)]
struct Placed {
    text: String,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    /// Whether the line before or the line after it, close by, starts at this line's left edge:
    /// the line is set at an indent with a block of lines, not alone in the middle. Known only
    /// once the lines it stands among are (see [`mark_shared_edges`]); false until then.
    at_neighbour_edge: bool,
    /// Whether every word of the line that has a letter or a digit is set in bold, and at least
    /// one does. A mark or a rule typed on the line (`____`) says nothing of the weight it is set
    /// in, so it is left out. Always `false` for a recognised page, whose words have no face.
    all_bold: bool,
    /// Whether any word of the line that has a letter or a digit is set in bold.
    any_bold: bool,
    /// The width of the line's first word, measured: from its text layer's glyphs, or a recognised
    /// word's own box; `None` where neither says.
    first_word: Option<f32>,
    /// The line's own word space: the text layer's, else the narrowest gap between its words.
    word_space: Option<f32>,
    /// Whether the line stands further below the line before it in the list than the lines around
    /// them stand from each other: space was left there (a blank line, space after a paragraph).
    /// Known only once the lines it stands among are (see [`mark_blank_lines`]); false until then.
    blank_above: bool,
    /// The left and right edges of the column the line is set in, when it is one of two lines or
    /// more stacked at a line spacing that overlap each other horizontally and text stands beside
    /// them (a table cell): the right edge is where that text begins. Known only once the lines it
    /// stands among are (see [`mark_columns`]); `None` until then, and for a line alone or in a
    /// block with nothing beside it, which are judged against the page's column.
    column: Option<(f32, f32)>,
    /// The right edge three lines or more of the stack the line stands in end at (a block set in from
    /// the page's column, a justified paragraph): the measure its wrapped lines are set to where no
    /// text beside it bounds a column. `None` for a line alone, a pair and a ragged block.
    stack_right: Option<f32>,
}

impl Placed {
    /// The line's text and box; `None` for a line with no usable word (no text, or a box that is
    /// not a box: those are left out rather than allowed to poison the page's geometry).
    fn of(line: &Line) -> Option<Placed> {
        let text = line.text();
        if text.trim().is_empty() {
            return None;
        }
        let one_word = |word: &crate::Word| !word.text.contains(char::is_whitespace);
        let width_of = |word: &crate::Word| {
            let width = match word.measure {
                Some(measure) => Some(measure.first_word),
                None if one_word(word) => Some(word.rect[2] - word.rect[0]),
                None => None,
            };
            width.filter(|width| width.is_finite() && *width > 0.0)
        };
        let height_of = |word: &crate::Word| word.rect[3] - word.rect[1];
        let mut first_word = line.words.first().and_then(width_of);
        // A word split between pieces of a row (a superscript, a change of style) goes on with no
        // space after the first piece.
        for pair in line.words.windows(2) {
            let [before, after] = pair else { break };
            if !one_word(before) || after.rect[0] - before.rect[2] > 0.1 * height_of(before) {
                break;
            }
            first_word = first_word.zip(width_of(after)).map(|(sum, more)| sum + more);
        }
        let word_space = line.words.first().and_then(|word| word.measure).and_then(|measure| measure.word_space).or_else(|| {
            line.words
                .windows(2)
                .filter_map(|pair| {
                    let [before, after] = pair else { return None };
                    let gap = after.rect[0] - before.rect[2];
                    (gap.is_finite() && gap > 0.1 * height_of(before)).then_some(gap)
                })
                .reduce(f32::min)
        });
        let lettered = || line.words.iter().filter(|word| word.text.chars().any(char::is_alphanumeric));
        let (all_bold, any_bold) = (lettered().count() > 0 && lettered().all(|word| word.bold), lettered().any(|word| word.bold));
        let mut placed = Placed {
            text,
            left: f32::INFINITY,
            top: f32::INFINITY,
            right: f32::NEG_INFINITY,
            bottom: f32::NEG_INFINITY,
            at_neighbour_edge: false,
            all_bold,
            any_bold,
            first_word,
            word_space,
            blank_above: false,
            column: None,
            stack_right: None,
        };
        for word in &line.words {
            let [left, top, right, bottom] = word.rect;
            if ![left, top, right, bottom].iter().all(|value| value.is_finite()) {
                continue;
            }
            placed.left = placed.left.min(left);
            placed.top = placed.top.min(top);
            placed.right = placed.right.max(right);
            placed.bottom = placed.bottom.max(bottom);
        }
        (placed.right > placed.left && placed.bottom > placed.top).then_some(placed)
    }

    fn height(&self) -> f32 {
        self.bottom - self.top
    }

    fn centre(&self) -> f32 {
        (self.left + self.right) / 2.0
    }
}

/// The most lines [`mark_columns`] compares with each other, two at a time.
const MAX_COLUMN_LINES: usize = 2000;

/// Marks, over every line of the page in reading order (not only the flowing ones: a cell is bounded
/// by the text of the block beside it), the column each line is set in, and, for the lines of a
/// caption's blocks, the blank lines (the flowing lines get theirs over the flowing run). Headers
/// and footers are no part of the page's text.
fn mark_page_lines(ordered: &[&Region], lines: &mut [Vec<Placed>], frame: &Frame) {
    let mut flat: Vec<Placed> = Vec::new();
    let mut owner: Vec<(usize, usize)> = Vec::new();
    for (at, (region, placed)) in ordered.iter().zip(lines.iter()).enumerate() {
        if matches!(region.kind, RegionKind::Header | RegionKind::Footer) {
            continue;
        }
        for (index, line) in placed.iter().enumerate() {
            flat.push(line.clone());
            owner.push((at, index));
        }
    }
    mark_blank_lines(&mut flat, frame);
    mark_columns(&mut flat, frame);
    for (marked, (at, index)) in flat.iter().zip(owner) {
        let caption = ordered.get(at).is_some_and(|region| matches!(region.kind, RegionKind::Caption | RegionKind::CaptionColumn));
        if let Some(line) = lines.get_mut(at).and_then(|placed| placed.get_mut(index)) {
            line.column = marked.column;
            line.stack_right = marked.stack_right;
            if caption {
                line.blank_above = marked.blank_above;
            }
        }
    }
}

/// Marks the column each line is set in. A table cell has an edge of its own, which the page's
/// column (`Frame`) does not say: every line of a cell's wrapped name is short of the page's. The
/// lines of one column are the lines stacked at a line spacing (a step to the nearest line below,
/// within `PITCH_SHARE` times the page's pitch, or the gap `close` takes for a line spacing where
/// the pitch is unknown) that overlap each other horizontally (`COLUMN_OVERLAP`, as page layout's
/// blocks do), so a blank line ends the stack and two columns side by side, on one baseline or not,
/// are two. The stack's left is its shared lowest edge (the rule the page's own is found by), else its
/// leftmost line. Its right is where its own cell's text is seen to reach ([`cell_edge`]). The text
/// beside it, the nearest line, not in the stack, that shares rows with it and starts at or past its
/// rightmost line, begins past the column's edge by a gutter the page does not draw, so it only bounds
/// the edge: it stands for it where the cell's own lines show none. A line's own right edge cannot
/// say where its column ends (two ragged lines that happen to end together are no edge). A stack with
/// nothing beside it (an address block, a body paragraph) is open page up to the page's column, and is
/// judged against it as before.
fn mark_columns(lines: &mut [Placed], frame: &Frame) {
    if lines.len() > MAX_COLUMN_LINES {
        return;
    }
    let middle = |line: &Placed| (line.top + line.bottom) / 2.0;
    let floor = 0.5 * frame.body_height;
    let mut stack: Vec<usize> = (0..lines.len()).collect();
    fn root(stack: &[usize], mut at: usize) -> usize {
        while let Some(&up) = stack.get(at) {
            if up == at {
                break;
            }
            at = up;
        }
        at
    }
    for (at, above) in lines.iter().enumerate() {
        // The nearest line below that overlaps this one horizontally.
        let below = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                let overlap = above.right.min(line.right) - above.left.max(line.left);
                overlap >= COLUMN_OVERLAP * (above.right - above.left).min(line.right - line.left) && middle(line) - middle(above) > floor
            })
            .min_by(|(_, a), (_, b)| middle(a).total_cmp(&middle(b)));
        let Some((next, line)) = below else { continue };
        let step = middle(line) - middle(above);
        let spaced = if frame.pitch > 0.0 { step <= PITCH_SHARE * frame.pitch } else { line.top - above.bottom <= LINE_GAP * line.height() };
        if spaced {
            let (a, b) = (root(&stack, at), root(&stack, next));
            if a != b
                && let Some(slot) = stack.get_mut(b)
            {
                *slot = a;
            }
        }
    }
    let mut columns: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for at in 0..lines.len() {
        columns.entry(root(&stack, at)).or_default().push(at);
    }
    let tolerance = EDGE_SHARE * frame.body_height;
    for members in columns.values().filter(|members| members.len() >= 2) {
        let column = {
            let stacked: Vec<&Placed> = members.iter().filter_map(|at| lines.get(*at)).collect();
            let lefts: Vec<f32> = stacked.iter().map(|line| line.left).collect();
            let left = shared_edge(lefts.clone(), tolerance, true).or_else(|| lefts.iter().copied().reduce(f32::min));
            let beside = lines
                .iter()
                .enumerate()
                .filter(|(at, _)| !members.contains(at))
                .map(|(_, line)| line)
                .filter(|other| {
                    // The text begins at or past the right end of the stack's lines on the rows it
                    // shares: a line that crosses a gutter (a court's name over both cells) shares no
                    // rows with the text beside the cell and takes no part in where it begins.
                    let reach = stacked
                        .iter()
                        .filter(|line| other.bottom.min(line.bottom) - other.top.max(line.top) > floor)
                        .map(|line| line.right)
                        .fold(f32::NEG_INFINITY, f32::max);
                    reach.is_finite() && other.left >= reach - tolerance
                })
                .map(|line| line.left)
                .reduce(f32::min);
            left.zip(beside).map(|(left, beside)| (left, cell_edge(lines, members, (left, beside), tolerance).unwrap_or(beside)))
        };
        let stack_right = (members.len() >= 3)
            .then(|| three_share(members.iter().filter_map(|at| lines.get(*at)).map(|line| line.right).collect(), tolerance))
            .flatten();
        for at in members {
            if let Some(line) = lines.get_mut(*at) {
                line.column = column;
                line.stack_right = stack_right;
            }
        }
    }
}

/// The right edge the text of one cell shows: the cell of the stack `members`, between the column's
/// `left` and where the text beside it begins. The cell runs up and down as far as the gutter does,
/// to a line that crosses it, so it takes in the lines set against the cell's right that overlap
/// none of the stack's. Its edge is an end that lines of different starts share (set flush right), or
/// that three lines share (a justified block), and that no line of the cell reaches past. `None` when
/// the cell's lines show no edge.
fn cell_edge(lines: &[Placed], members: &[usize], (left, beside): (f32, f32), tolerance: f32) -> Option<f32> {
    let crosses = |line: &Placed| line.left < beside && line.right > beside + tolerance;
    let own: Vec<&Placed> = members.iter().filter_map(|at| lines.get(*at)).filter(|line| !crosses(line)).collect();
    let first = own.iter().map(|line| line.top).reduce(f32::min)?;
    let last = own.iter().map(|line| line.bottom).reduce(f32::max)?;
    let above = lines.iter().filter(|line| crosses(line) && line.top < first).map(|line| line.bottom).fold(f32::NEG_INFINITY, f32::max);
    let below = lines.iter().filter(|line| crosses(line) && line.bottom > last).map(|line| line.top).fold(f32::INFINITY, f32::min);
    let cell: Vec<&Placed> = lines
        .iter()
        .filter(|line| line.left >= left - tolerance && line.right <= beside && line.top >= above - tolerance && line.bottom <= below + tolerance)
        .collect();
    let flush = cell
        .iter()
        .filter(|line| cell.iter().any(|other| (other.right - line.right).abs() <= tolerance && (other.left - line.left).abs() > tolerance))
        .map(|line| line.right)
        .reduce(f32::max);
    let justified = three_share(cell.iter().map(|line| line.right).collect(), tolerance);
    let reach = cell.iter().map(|line| line.right).reduce(f32::max)?;
    flush.into_iter().chain(justified).reduce(f32::max).filter(|edge| *edge >= reach - tolerance)
}

/// Marks the lines that stand a blank line below the line before them. A line spacing is the
/// distance between neighbouring lines of one paragraph, and a paragraph that is set apart has more
/// than that between its last line and the next one's first: more than [`PITCH_SHARE`] times the
/// steps on either side of it (their mean), measured between the lines' middles as `close` measures
/// a line's place. The reference is local, the lines around the step, and not the page's one pitch:
/// a page that sets a single-spaced block among double-spaced text has no one line spacing. A step
/// with no step beside it to compare with is never a blank line. Where a line's box is taller than
/// its type the gap between boxes is smaller than the space left, so the gap is no evidence; the
/// step is.
fn mark_blank_lines(lines: &mut [Placed], frame: &Frame) {
    let middle = |line: &Placed| (line.top + line.bottom) / 2.0;
    let floor = 0.5 * frame.body_height;
    // The step down from the line before `at` to the line `at`; none for two rows on one baseline.
    let step = |at: usize| -> Option<f32> {
        let (above, below) = (lines.get(at.checked_sub(1)?)?, lines.get(at)?);
        let down = middle(below) - middle(above);
        (down.is_finite() && down > floor).then_some(down)
    };
    let blank: Vec<bool> = (0..lines.len())
        .map(|at| {
            let Some(own) = step(at) else { return false };
            let around: Vec<f32> = [at.checked_sub(1).and_then(step), step(at + 1)].into_iter().flatten().collect();
            !around.is_empty() && own > PITCH_SHARE * (around.iter().sum::<f32>() / around.len() as f32)
        })
        .collect();
    for (line, blank) in lines.iter_mut().zip(blank) {
        line.blank_above = blank;
    }
}

/// Marks the lines that stand at a neighbouring line's left edge. A block set in from both
/// margins (a quotation, a relief item's wrapped lines, a signature block) is lines of one left
/// edge, each of which can look centred by its own length; a title set in the middle has edges of
/// its own. The edges are compared by the tolerance the page's column edges are
/// (`EDGE_SHARE`), and only for a neighbour that is the next line down ([`close`]), not one that
/// happens to be listed beside it.
fn mark_shared_edges(lines: &mut [Placed], frame: &Frame) {
    let tolerance = EDGE_SHARE * frame.body_height;
    let shared: Vec<bool> = lines
        .iter()
        .enumerate()
        .map(|(at, line)| {
            let same_edge = |other: &Placed| (other.left - line.left).abs() <= tolerance;
            let above = at.checked_sub(1).and_then(|before| lines.get(before)).is_some_and(|other| same_edge(other) && close(other, line, frame));
            let below = lines.get(at + 1).is_some_and(|other| same_edge(other) && close(line, other, frame));
            above || below
        })
        .collect();
    for (line, shared) in lines.iter_mut().zip(shared) {
        line.at_neighbour_edge = shared;
    }
}

/// The usable lines of a region, with their boxes measured from their words.
fn placed_lines(lines: &[Line]) -> Vec<Placed> {
    lines.iter().filter_map(Placed::of).collect()
}

/// The page's body text column and its dominant line height, measured from the flowing text.
struct Frame {
    body_height: f32,
    left: f32,
    right: f32,
    /// How far apart the tops of the flowing text's neighbouring lines are, taken from the lower
    /// quartile of the steps so a blank line between paragraphs does not set it; 0.0 when the
    /// page has too few lines to say.
    pitch: f32,
    /// The right edges the document's pages share, beyond this page's own.
    document_edges: Vec<f32>,
}

impl Frame {
    /// The frame of `regions`, from the text regions' lines where there are any (a signature or
    /// caption block can sit indented, and a header or footer need not sit in the column at all).
    fn of(regions: &[&Region], lines: &[Vec<Placed>]) -> Frame {
        let mut body: Vec<&Placed> = Vec::new();
        let mut other: Vec<&Placed> = Vec::new();
        let mut steps: Vec<f32> = Vec::new();
        for (region, placed) in regions.iter().zip(lines) {
            if matches!(region.kind, RegionKind::Header | RegionKind::Footer) {
                continue;
            }
            let flowing = matches!(region.kind, RegionKind::Text | RegionKind::ListItem | RegionKind::Table | RegionKind::Other);
            if flowing {
                steps.extend(
                    placed.windows(2).filter_map(|pair| pair.last().zip(pair.first()).map(|(b, a)| b.top - a.top)).filter(|step| *step > 0.0),
                );
            }
            for line in placed {
                other.push(line);
                if flowing {
                    body.push(line);
                }
            }
        }
        let measured = if body.is_empty() { other } else { body };
        let heights: Vec<f32> = measured.iter().map(|line| line.height()).collect();
        steps.sort_by(f32::total_cmp);
        let pitch = if steps.len() >= 2 { steps.get(steps.len() / 4).copied().unwrap_or(0.0) } else { 0.0 };
        let body_height = median(&heights);
        let tolerance = EDGE_SHARE * body_height;
        Frame {
            body_height,
            left: column_edge(measured.iter().map(|line| line.left).collect(), tolerance, true),
            right: column_edge(measured.iter().map(|line| line.right).collect(), tolerance, false),
            pitch,
            document_edges: Vec::new(),
        }
    }

    fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    fn centre(&self) -> f32 {
        (self.left + self.right) / 2.0
    }

    /// Whether the line is set larger than the body text.
    fn enlarged(&self, line: &Placed) -> bool {
        self.body_height > 0.0 && line.height() >= HEADING_SCALE * self.body_height
    }

    /// Whether the line is centred in the text column.
    fn centred(&self, line: &Placed) -> bool {
        self.width() > 0.0 && (line.centre() - self.centre()).abs() <= CENTRE_SHARE * self.width()
    }

    /// Whether the line ends its paragraph: it stops well short of the column's right edge.
    /// The slack is a SHARE of the column, not a fixed number of points: recognised boxes vary
    /// by more than a fixed slack allows, and a fixed one makes every wrapped line look final.
    fn short(&self, line: &Placed) -> bool {
        // The column the line is set in, the page's where it has none of its own.
        let (left, right) = line.column.unwrap_or((self.left, self.right));
        let width = (right - left).max(0.0);
        width > 0.0 && line.right < left + SHORT_LINE * width
    }
}

/// How far apart two lines' edges may be (in heights of the body's line) and still be one edge.
const EDGE_SHARE: f32 = 0.5;

/// The outer edge of a text column, from the edges of its lines: the outermost one that a second
/// line also stands at, within `tolerance` (the lowest for a left edge, the highest for a right one).
/// A line alone out there (a mark the recogniser read in the margin and set into the line it
/// stands beside) is not an edge of the column; with no two lines at one edge, the outermost one
/// stands as before. 0.0 for no lines.
fn column_edge(edges: Vec<f32>, tolerance: f32, lowest: bool) -> f32 {
    let outermost = edges.iter().copied().reduce(if lowest { f32::min } else { f32::max });
    shared_edge(edges, tolerance, lowest).or(outermost).unwrap_or(0.0)
}

/// The outermost edge that a second line also stands at, within `tolerance` (the lowest for a left
/// edge, the highest for a right one); none when no two lines share an edge.
fn shared_edge(mut edges: Vec<f32>, tolerance: f32, lowest: bool) -> Option<f32> {
    edges.sort_by(f32::total_cmp);
    if !lowest {
        edges.reverse();
    }
    edges.iter().zip(edges.iter().skip(1)).find(|(edge, next)| (**next - **edge).abs() <= tolerance).map(|(edge, _)| *edge)
}

/// The outermost edge that three of `edges` stand at, within `tolerance`: the measure a block's
/// lines are set to, which two lines may reach by chance and three do not; none for fewer.
fn three_share(mut edges: Vec<f32>, tolerance: f32) -> Option<f32> {
    edges.sort_by(|a, b| b.total_cmp(a));
    edges.windows(3).find(|window| matches!(window, [first, _, last] if first - last <= tolerance)).and_then(|window| window.first().copied())
}

/// The middle of `values` (the mean of the two middles for an even count); 0.0 for none.
fn median(values: &[f32]) -> f32 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    let len = sorted.len();
    if len == 0 {
        return 0.0;
    }
    if len % 2 == 1 {
        return sorted.get(len / 2).copied().unwrap_or(0.0);
    }
    let lower = sorted.get(len / 2 - 1).copied().unwrap_or(0.0);
    let upper = sorted.get(len / 2).copied().unwrap_or(0.0);
    (lower + upper) / 2.0
}

/// What a line is on its own, before lines are grouped into paragraphs.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    Numbered(u32),
    PointLabel,
    Signature,
    Exhibit,
    /// An enlarged, centred, all-caps heading.
    Heading,
    /// All caps and longer than one word, but not enlarged: a heading set in body size, or a
    /// label. Body text never merges into it.
    Label,
    Plain,
}

/// What `line` is, by its text and then by its geometry against the page's frame.
fn role_of(line: &Placed, frame: &Frame) -> Role {
    if let Some((number, _)) = decimal_marker(&line.text) {
        return Role::Numbered(number);
    }
    if point_label(&line.text) {
        return Role::PointLabel;
    }
    if is_signature_line(&line.text) {
        return Role::Signature;
    }
    if is_exhibit_label(line.text.trim_start()) {
        return Role::Exhibit;
    }
    if !heading_shaped(&line.text) && !title_shaped(line, frame) {
        return Role::Plain;
    }
    if frame.enlarged(line) && frame.centred(line) { Role::Heading } else { Role::Label }
}

/// Whether `line` is a title set in the middle of the column: short, narrower than the column,
/// centred, and no sentence. Court papers centre their headings in the body's own size and mark
/// them by bold, capitals or underline; the recogniser sees the position, and a left-aligned last
/// line of a paragraph is never centred. A line that shares its left edge with the line beside it
/// is set at an indent with that block, however near the middle its own length puts it.
fn title_shaped(line: &Placed, frame: &Frame) -> bool {
    let text = line.text.trim();
    let words = text.split_whitespace().count();
    let ends_sentence = text.ends_with(['.', ',', ';', ':']);
    frame.centred(line)
        && !line.at_neighbour_edge
        && (line.right - line.left) < TITLE_WIDTH * frame.width()
        && (1..=TITLE_WORDS).contains(&words)
        && !ends_sentence
        && text.chars().any(char::is_alphabetic)
}

/// Whether `line` opens a paragraph by its first-line indent: it starts well to the right of the
/// line before, which does not itself open a list item (an item's wrapped lines hang to the right
/// of its marker). A label and its text (`Re: ...`) hang the same way: the wrapped lines stand at
/// the text after the label.
fn opens_paragraph(prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    let led_by_marker = matches!(role_of(prev, frame), Role::Numbered(_)) || marker_led(&prev.text) || label_led(&prev.text);
    !led_by_marker && line.left - prev.left >= PARAGRAPH_INDENT * line.height()
}

/// Bullets that mark a list item wherever they stand, including the Symbol and Wingdings bullets
/// Word writes into its PDFs (U+F0B7, U+F0A7): a bullet never continues a sentence.
pub const BULLETS: [char; 11] = ['•', '◦', '▪', '‣', '⁃', '●', '○', '■', '□', '\u{F0B7}', '\u{F0A7}'];

/// The marker a line opens with, as its token without the brackets or the closing `.` or `)`.
fn marker_token(text: &str) -> Option<&str> {
    let token = text.split_whitespace().next()?;
    token.strip_prefix('(').and_then(|t| t.strip_suffix(')')).or_else(|| token.strip_suffix('.')).or_else(|| token.strip_suffix(')'))
}

/// Whether `text` opens with a list marker: `(b)`, `iv.`, `1)`, `A.`.
fn marker_led(text: &str) -> bool {
    marker_token(text).is_some_and(|t| (1..=4).contains(&t.chars().count()) && t.chars().all(char::is_alphanumeric))
}

/// Whether `text` opens with a label and its text: one word of letters only, ending in a colon,
/// and more text after it on the line (`Re:`, `cc:`, `From:`). By shape, not by a list of words: the
/// label and its text may be two pieces of a text page or one row.
fn label_led(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let label = words.next().and_then(|word| word.strip_suffix(':'));
    label.is_some_and(|label| !label.is_empty() && label.chars().all(char::is_alphabetic)) && words.next().is_some()
}

/// Whether `text` is nothing but a typed list marker (`1.`, `12)`, `a.`, `(b)`, `(iv)`), which a
/// list item's text follows at a tab stop.
pub fn is_item_marker(text: &str) -> bool {
    let text = text.trim();
    let Some(token) = marker_token(text).filter(|_| !text.contains(char::is_whitespace)) else { return false };
    let numeral = (1..=3).contains(&token.len()) && token.chars().all(|c| c.is_ascii_digit());
    let letter = token.chars().count() == 1 && token.chars().all(char::is_alphabetic);
    numeral || letter || (text.ends_with(')') && is_roman_number(token))
}

/// Whether `text`, the line after `prev`, opens a list item by a typed marker no sentence starts with: a number (`(3)`,
/// `3)`, `3.`), or a letter or roman numeral in brackets or before a `)` (`(c)`, `d)`, `(iv)`), and `prev` ends an item (a `;`, `:` or full stop that ends a sentence, or `and` or `or`). A
/// upper case letter before a full stop (`J.`) or a short word (`Dr.`) is the start of a name, not an item.
/// A line ends its item only where the writer broke it: a line the next line's first word would not
/// have fitted on wrapped, the writer did not end it there, so it ends nothing whatever its last
/// character is ([`room_for_next_word`]). Where the paragraph opened with a marker and this line
/// opens with the one that follows it, the writer is setting the next member of the list the
/// paragraph opened, so the line ended its item even at the edge (an item can fill its last line or
/// overrun it). A bullet
/// never continues a sentence, so it opens an item wherever the line before it ends.
fn opens_item(first: &Placed, prev_line: &Placed, line: &Placed, frame: &Frame) -> bool {
    let (prev, text) = (prev_line.text.as_str(), line.text.as_str());
    if text.trim_start().starts_with(BULLETS) {
        return true;
    }
    // An item opens because the one before it ended: a number in brackets after a word that
    // leaves the sentence open ("thirty (30) days") is the sentence going on.
    let prev = prev.trim_end();
    let last = prev.rsplit(char::is_whitespace).next().unwrap_or_default();
    let ended = prev.ends_with([';', ':'])
        || (prev.ends_with('.') && !names_number(last))
        || last.eq_ignore_ascii_case("and")
        || last.eq_ignore_ascii_case("or");
    let Some(token) = marker_token(text) else { return false };
    let bracketed = text.split_whitespace().next().is_some_and(|t| t.ends_with(')'));
    let numeral = (1..=3).contains(&token.len()) && token.chars().all(|c| c.is_ascii_digit());
    let one_letter = token.chars().count() == 1 && token.chars().all(char::is_alphabetic);
    // A lower case letter before a full stop is an item (`b.`) once the item before it has ended;
    // an upper case one is an initial.
    let lower = one_letter && token.chars().all(char::is_lowercase);
    let letter = (bracketed && (one_letter || is_roman_number(token))) || lower;
    let wrapped = !room_for_next_word(prev_line, line, frame);
    ended && (!wrapped || follows_marker(&first.text, text)) && (numeral || letter)
}

/// Whether `text` opens with the marker that comes right after the one `first` opens with: the
/// same style (`(c)`, `3)`, `b.`), and the next number, the next letter of the same case, or the
/// next roman numeral. A marker both a letter and a numeral (`(i)`) is the successor on either
/// reading: `(i)` is followed by `(ii)` as a numeral and by `(j)` as a letter.
fn follows_marker(first: &str, text: &str) -> bool {
    let (Some(a), Some(b)) = (marker_token(first), marker_token(text)) else { return false };
    let style = |t: &str| {
        let token = t.split_whitespace().next().unwrap_or_default();
        (token.starts_with('('), token.ends_with(')'), token.ends_with('.'))
    };
    if style(first) != style(text) {
        return false;
    }
    if let (Ok(x), Ok(y)) = (a.parse::<u32>(), b.parse::<u32>()) {
        return x.checked_add(1) == Some(y);
    }
    if a.chars().all(char::is_lowercase) != b.chars().all(char::is_lowercase) {
        return false;
    }
    let letters = match (a.chars().next(), b.chars().next()) {
        (Some(x), Some(y)) if a.chars().count() == 1 && b.chars().count() == 1 && x.is_alphabetic() => char::from_u32(x as u32 + 1) == Some(y),
        _ => false,
    };
    let numeral = |t: &str| (1..=999).find(|n| to_roman(*n) == t.to_ascii_uppercase());
    letters || numeral(a).zip(numeral(b)).is_some_and(|(x, y)| x + 1 == y)
}

/// Whether `word` is an abbreviation with its full stop that names the number written after it
/// (`No.`, `Nos.`, `Vol.`, `p.`, `Art.`): that full stop ends no sentence, and the number that
/// follows is the one it names, not the next item's marker.
fn names_number(word: &str) -> bool {
    const ABBREVIATIONS: [&str; 15] = ["No", "NO", "Nos", "NOS", "Vol", "Vols", "p", "pp", "para", "paras", "Art", "Sec", "Sect", "Ch", "Fig"];
    word.trim_start_matches(['(', '"', '\u{201C}']).strip_suffix('.').is_some_and(|stem| ABBREVIATIONS.contains(&stem))
}

/// Whether `line` returns to the left edge of the paragraph's first line after lines that stand
/// right of it: a hanging item (a marker at the margin, its text and wrapped lines at a tab stop)
/// is over, and the line at the marker's edge opens the next. A first line indented right of the
/// lines under it is the other shape, and the line that returns left there is its second line. The
/// edges are compared by the tolerance the page's column edges are (`EDGE_SHARE`): a quarter-inch
/// hang is no more than a paragraph's first-line indent but is well beyond alignment noise.
fn returns_to_hang(first: &Placed, prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    let tolerance = EDGE_SHARE * frame.body_height;
    prev.left - first.left > tolerance && (line.left - first.left).abs() <= tolerance
}

/// Whether `line` continues the paragraph `prev` belongs to.
fn continues(first: &Placed, prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    let result = continues_rule(first, prev, line, frame);
    trace::pair(first, prev, line, frame, result);
    result
}

fn continues_rule(first: &Placed, prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    // A paragraph does not change from a line set wholly in bold to one with no bold in it at a
    // line break: the bold line is a heading and the line under it opens the text it heads, however
    // near it stands, however little it is indented, and however far the heading runs.
    if prev.all_bold && !line.any_bold {
        return false;
    }
    let (prev_role, line_role) = (role_of(prev, frame), role_of(line, frame));
    // A heading is set apart from the text before it: it never begins on the line a wrapped line runs
    // into. Capitals in a name or a caption are the typeface of the text, so a line that wrapped into a
    // line of capitals (or out of one) goes on with it, whatever the capitals' own shape and whichever
    // of the two the paragraph opened with: a change of letter case ends nothing. A bold line is a
    // heading by its weight and is left to the rule above. Whether a line wrapped is the question of
    // whether the next word would have fitted; a paragraph that opens with a line of capitals is taken
    // for body text only where the measure shows the line wrapped, and where nothing measures it is not
    // (a sender's name above its address is the same shape).
    let heading_like = |role: Role| matches!(role, Role::Heading | Role::Label);
    let body = matches!(role_of(first, frame), Role::Plain | Role::Numbered(_));
    if (body || next_word_fits(prev, line, frame) == Some(false))
        && (heading_like(line_role) || heading_like(prev_role))
        && matches!(line_role, Role::Plain | Role::Heading | Role::Label)
        && !(line.all_bold && !prev.any_bold)
        && wrapped_into(prev, line, frame)
    {
        return true;
    }
    match (prev_role, line_role) {
        (Role::Numbered(_) | Role::Plain, Role::Plain) => {
            !ended(prev, line, frame)
                && close(prev, line, frame)
                && !opens_paragraph(prev, line, frame)
                && !opens_item(first, prev, line, frame)
                && !returns_to_hang(first, prev, line, frame)
                && !steps_left(first, prev, line, frame)
        }
        // A heading that wrapped leaves its last word alone on a line, which is no heading by
        // itself (a heading is two words or more).
        (Role::Heading | Role::Label, Role::Plain) => {
            capitals_word(&line.text) && !is_list_item(&prev.text) && font_agrees(prev.height(), line.height()) && close(prev, line, frame)
        }
        // A heading keeps one case style across a line break, as a paragraph keeps its weight: a line
        // of capitals followed by one in mixed case is a heading and its subtitle, not a wrap. (The
        // roles do not say it: a heading set in the body's size is a `Label` either way.)
        (Role::Heading | Role::Label, Role::Heading | Role::Label) => {
            capitals_line(&prev.text) == capitals_line(&line.text)
                && !is_list_item(&prev.text)
                && !is_list_item(&line.text)
                && font_agrees(prev.height(), line.height())
                && close(prev, line, frame)
        }
        _ => false,
    }
}

/// Whether `line` is where `prev` wrapped to: `prev` fills the column, ends no sentence, and `line`
/// is the next line down in the same font and at the same left edge.
fn wrapped_into(prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    !ended(prev, line, frame)
        && !ends_sentence(&prev.text)
        && font_agrees(prev.height(), line.height())
        && (line.left - prev.left).abs() <= EDGE_SHARE * frame.body_height
        && close(prev, line, frame)
}

/// Whether the first word of `line` would have fitted on the end of `prev`: a line wraps only because
/// the next word did not fit, so a line it would have fitted on was ended by its writer, wherever the
/// line stops. The word's width is measured, not estimated ([`Placed::of`]), and the space before it
/// is the line before's own (a quarter of its height, a Times space, for a row of one word). The room
/// is what is left between the line's right end and the nearest right edge at or past it: that of the
/// column bounded by the text beside it (else the edge three lines of its stack end at), the page's,
/// or one the document's pages share. The nearest can only shrink the room, so it errs toward a line
/// that wrapped. `None` for a word with no measure and for a line that reaches past every edge: no
/// room is measured there, and the share of the column the line fills ([`Frame::short`]) stands
/// alone.
fn next_word_fits(prev: &Placed, line: &Placed, frame: &Frame) -> Option<bool> {
    let needed = next_word_needs(prev, line)?;
    let tolerance = EDGE_SHARE * frame.body_height;
    let right = prev
        .column
        .map(|(_, right)| right)
        .or(prev.stack_right)
        .into_iter()
        .chain([frame.right])
        .chain(frame.document_edges.iter().copied())
        .filter(|edge| *edge >= prev.right - tolerance)
        .reduce(f32::min)?;
    Some(right - prev.right > needed)
}

/// Whether the measure shows room for the first word of `line` on the end of `prev`
/// ([`next_word_fits`]).
fn room_for_next_word(prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    next_word_fits(prev, line, frame) == Some(true)
}

/// The room the first word of `line` needs on the end of `prev`: its width and the space before it;
/// `None` where it has no measure.
fn next_word_needs(prev: &Placed, line: &Placed) -> Option<f32> {
    line.first_word.map(|word| word + prev.word_space.unwrap_or(0.25 * prev.height()))
}

/// Whether the line before `line` ended: the measure shows room for the first word of `line` on its
/// end ([`next_word_fits`]). Where nothing measures it, a line that stops well short of its column
/// ([`Frame::short`]) is taken for ended: the share of the column a line fills only stands for the
/// measure.
fn ended(prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    next_word_fits(prev, line, frame).unwrap_or_else(|| frame.short(prev))
}

/// Whether `line`, which stands left of the line before it, is no line of that paragraph. A
/// paragraph's lines share one alignment: a left margin, with a first-line indent above it, so a line
/// goes left of the one before it only as a return from an indent, and a return lands on an edge: a
/// modest step (a tab stop, `MODEST_INDENT` of the body's line heights), or farther, up to
/// `MAX_INDENT`, at the column's left edge or one the lines after it share. A line that moves left by
/// more than that, or to no edge (a line set right above one set centred, a rule typed under a line
/// set right), is another paragraph. A marker-led paragraph's lines also stand at its text's edge
/// (hanging), at its marker's edge, or back at the column's left edge (a numbered paragraph set with
/// its marker at a first-line indent), and none stands left of the marker anywhere else.
fn steps_left(first: &Placed, prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    let tolerance = EDGE_SHARE * frame.body_height;
    let left = line.column.map_or(frame.left, |(left, _)| left);
    let at_margin = (line.left - left).abs() <= tolerance || (line.left - frame.left).abs() <= tolerance;
    let item = matches!(role_of(first, frame), Role::Numbered(_)) || marker_led(&first.text);
    if item && first.left - line.left > tolerance && !at_margin {
        return true;
    }
    let step = prev.left - line.left;
    step > MODEST_INDENT * frame.body_height && (step > MAX_INDENT * frame.body_height || !(at_margin || line.at_neighbour_edge))
}

/// Whether `text` ends on a mark that closes a sentence or an item.
fn ends_sentence(text: &str) -> bool {
    text.trim_end().ends_with(['.', ';', ':', '?', '!'])
}

/// Whether two lines are a line spacing apart, the second below the first: close enough to be one
/// paragraph (a blank line between them opens a new one). A line spacing is the page's own pitch, so a double-spaced page's
/// lines are one paragraph's.
fn close(prev: &Placed, line: &Placed, frame: &Frame) -> bool {
    let height = line.height();
    let gap = line.top - prev.bottom;
    let at_pitch = frame.pitch > 0.0 && line.top - prev.top <= PITCH_SHARE * frame.pitch;
    // A line under the one before it: two rows on one baseline (a caption's two columns) are no
    // line spacing apart, however close their boxes. Measured between the lines' middles by the
    // page's body line height: a recognised line's box is as tall as its tallest word's, so its own
    // height says nothing of how far down it is.
    let middle = |l: &Placed| (l.top + l.bottom) / 2.0;
    let below = middle(line) - middle(prev) > 0.5 * frame.body_height;
    // Not a blank line: where space was left between them, the lines are a paragraph apart however
    // little of it the boxes show.
    height > 0.0 && below && !line.blank_above && gap >= -height && (gap <= LINE_GAP * height || at_pitch)
}

/// Whether two line heights are one font's: within 5 % of their mean.
fn font_agrees(first: f32, second: f32) -> bool {
    (first - second).abs() * HEIGHT_AGREEMENT <= first + second
}

/// Whether a line reads as a heading or a label rather than a sentence: every letter is upper
/// case and it is longer than one word. A recogniser reports no font weight, so capitals are the
/// emphasis an all-caps line was set in.
fn heading_shaped(text: &str) -> bool {
    let mut letters = 0usize;
    for c in text.chars() {
        if c.is_alphabetic() {
            letters += 1;
            if !c.is_uppercase() {
                return false;
            }
        }
    }
    letters > 0 && text.split_whitespace().count() >= 2
}

/// Whether every letter of `text` is upper case, and there is at least one: a line set in capitals.
fn capitals_line(text: &str) -> bool {
    text.chars().any(char::is_alphabetic) && text.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase)
}

/// Whether `text` is one word of two letters or more, every letter upper case.
fn capitals_word(text: &str) -> bool {
    let text = text.trim();
    !text.contains(char::is_whitespace)
        && text.chars().filter(|c| c.is_alphabetic()).count() >= 2
        && text.chars().all(|c| !c.is_alphabetic() || c.is_uppercase())
}

/// The number and the remaining text of a line opening with a typed decimal list marker
/// (`12. `): the prefix a real numbering definition replaces.
fn decimal_marker(text: &str) -> Option<(u32, &str)> {
    let text = text.trim_start();
    let digits = text.chars().take_while(|c| c.is_ascii_digit()).count();
    let number: u32 = text.get(..digits)?.parse().ok()?;
    let after = text.get(digits..)?.strip_prefix('.')?;
    let body = after.trim_start();
    (body.len() < after.len() && !body.is_empty()).then_some((number, body))
}

/// Whether a line opens with a point label: `POINT` and a roman numeral (`POINT II`).
fn point_label(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let Some(head) = words.next() else { return false };
    let Some(numeral) = words.next() else { return false };
    head.eq_ignore_ascii_case("POINT") && is_roman_number(numeral.trim_end_matches(['.', ':', ',']))
}

/// Whether `token` is a roman numeral up to 999, which is how points are numbered.
fn is_roman_number(token: &str) -> bool {
    let token = token.to_ascii_uppercase();
    !token.is_empty() && (1..=999).any(|n| to_roman(n) == token)
}

/// `n` in roman numerals.
fn to_roman(mut n: u32) -> String {
    const STEPS: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, glyph) in STEPS {
        while n >= value {
            out.push_str(glyph);
            n -= value;
        }
    }
    out
}

/// The paragraph kind a whole region's lines take, when the region is a block rather than
/// flowing text.
fn block_kind(kind: RegionKind) -> Option<ParagraphKind> {
    match kind {
        RegionKind::Header | RegionKind::Footer => Some(ParagraphKind::HeaderFooterBlock),
        RegionKind::Caption => Some(ParagraphKind::Caption),
        RegionKind::CaptionColumn => Some(ParagraphKind::CaptionColumn),
        RegionKind::Signature => Some(ParagraphKind::Signature),
        RegionKind::Exhibit => Some(ParagraphKind::Exhibit),
        RegionKind::Text | RegionKind::ListItem | RegionKind::Table | RegionKind::Picture | RegionKind::Other => None,
    }
}

/// A run's lines as one paragraph's text.
fn run_text(lines: &[Placed]) -> String {
    lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// A numbered item's text with the typed number removed from its first line: the number is
/// carried by [`Paragraph::number`], not printed into the text.
fn numbered_text(lines: &[Placed]) -> String {
    let Some(first) = lines.first() else { return String::new() };
    let mut out = decimal_marker(&first.text).map_or_else(|| first.text.clone(), |(_, body)| body.to_string());
    for line in lines.get(1..).unwrap_or_default() {
        out.push(' ');
        out.push_str(&line.text);
    }
    out
}

/// The paragraphs being built, in reading order, and the state the next line needs.
struct Builder<'a> {
    frame: &'a Frame,
    rect: crate::page_layout::Rect,
    rects: Vec<crate::page_layout::Rect>,
    /// The box of each line of each paragraph in `out`.
    members: Vec<Vec<crate::page_layout::Rect>>,
    out: Vec<Paragraph>,
    /// The paragraph just built was a point label, so the next heading is that point's heading.
    after_point_label: bool,
    /// The section headings and the line height each was recognised at, for level assignment.
    sections: Vec<(usize, f32, bool)>,
}

impl Builder<'_> {
    /// Adds one region's lines: a block region line by line, a flowing one grouped into
    /// paragraphs.
    fn add_region(&mut self, kind: RegionKind, lines: &[Placed]) {
        let Some(block) = block_kind(kind) else {
            self.flowing(lines);
            return;
        };
        // A block ends whatever point label came before it, even when it holds no lines.
        self.after_point_label = false;
        if matches!(kind, RegionKind::Caption | RegionKind::CaptionColumn) {
            self.caption_lines(block, lines);
            return;
        }
        // Each line of a block region is a paragraph of its own, at its own place.
        for line in lines {
            self.rect = crate::page_layout::Rect::new(line.left, line.top, line.right, line.bottom);
            self.push(block, line.text.clone(), None, std::slice::from_ref(line));
        }
    }

    /// Groups a caption's lines into paragraphs. The lines of a caption stand in columns, and an
    /// exporter reads the columns from where its lines are, but a party's name wrapped in its cell is
    /// one paragraph: a line that opens with plain text goes on with the lines that wrap into it by
    /// the rules body text is judged by ([`continues`], against the cell's own column). A line that
    /// opens with capitals (a court's name, a county) is a paragraph of its own: whether a line of
    /// capitals wrapped is the question of whether the next word would have fitted.
    fn caption_lines(&mut self, block: ParagraphKind, lines: &[Placed]) {
        let mut start = 0usize;
        let mut decided_break = false;
        for index in 1..=lines.len() {
            let before = index.checked_sub(1).and_then(|before| lines.get(before));
            // `None` where the lines are not judged at all.
            let continued = match (lines.get(start), before, lines.get(index)) {
                (Some(first), Some(prev), Some(line)) if matches!(role_of(first, self.frame), Role::Plain | Role::Numbered(_)) => {
                    Some(continues(first, prev, line, self.frame))
                }
                _ => None,
            };
            trace::caption(lines, start, index, continued == Some(true), self.frame);
            if continued == Some(true) {
                continue;
            }
            let Some(run) = lines.get(start..index) else { continue };
            self.rect = run
                .iter()
                .map(|line| crate::page_layout::Rect::new(line.left, line.top, line.right, line.bottom))
                .reduce(|a, b| a.union(b))
                .unwrap_or(self.rect);
            self.push(block, run_text(run), None, run);
            if let Some(paragraph) = self.out.last_mut() {
                paragraph.decided_break = decided_break;
            }
            trace::caption_paragraph(self.out.len().saturating_sub(1), decided_break);
            // Where the lines are not judged, only a line with a column of its own (text beside it)
            // says whether it ended: a title with nothing beside it has no measure to be judged by.
            decided_break = continued == Some(false)
                || before.zip(lines.get(index)).is_some_and(|(before, first)| {
                    before.column.is_some() && first.top > before.top && room_for_next_word(before, first, self.frame)
                });
            start = index;
        }
    }

    /// Groups flowing lines into paragraphs: a line continues the paragraph before it when
    /// [`continues`] says so.
    fn flowing(&mut self, lines: &[Placed]) {
        let mut start = 0usize;
        for index in 1..lines.len() {
            let (Some(prev), Some(line)) = (lines.get(index - 1), lines.get(index)) else { continue };
            let Some(first) = lines.get(start) else { continue };
            if !continues(first, prev, line, self.frame) {
                self.run(lines, start, index);
                start = index;
            }
        }
        self.run(lines, start, lines.len());
    }

    /// Pushes the paragraph the lines `start..end` make.
    fn run(&mut self, lines: &[Placed], start: usize, end: usize) {
        let Some(run) = lines.get(start..end) else { return };
        let Some(first) = run.first() else { return };
        let height = first.height();
        // A paragraph that opens in capitals and goes on in mixed case is text, not a heading.
        let heading = run.iter().all(|line| role_of(line, self.frame) != Role::Plain || capitals_word(&line.text));
        let (kind, number, text) = match role_of(first, self.frame) {
            Role::Numbered(number) => (ParagraphKind::Numbered(Decimal), Some(number), numbered_text(run)),
            Role::PointLabel => (ParagraphKind::PointLabel, None, run_text(run)),
            Role::Signature => (ParagraphKind::Signature, None, run_text(run)),
            Role::Exhibit => (ParagraphKind::Exhibit, None, run_text(run)),
            Role::Heading | Role::Label if heading => (self.heading_kind(), None, run_text(run)),
            Role::Heading | Role::Label => (ParagraphKind::Body, None, run_text(run)),
            Role::Plain => (ParagraphKind::Body, None, run_text(run)),
        };
        self.push(kind, text, number, run);
        if matches!(kind, ParagraphKind::SectionHeading { .. }) {
            let centred = self.out.last().is_some_and(|paragraph| paragraph.centred);
            self.sections.push((self.out.len().saturating_sub(1), height, centred));
        }
    }

    /// The kind a heading line makes: a point's heading when it follows a point label (so the
    /// points are lettered A, B, C … as siblings), a section heading otherwise.
    fn heading_kind(&mut self) -> ParagraphKind {
        if std::mem::take(&mut self.after_point_label) {
            ParagraphKind::PointHeading { letter: 'A' }
        } else {
            ParagraphKind::SectionHeading { level: 2 }
        }
    }

    fn push(&mut self, kind: ParagraphKind, text: String, number: Option<u32>, lines: &[Placed]) {
        let (indent_left, indent_first, line_spacing) = geometry(self.frame, lines);
        let bold = matches!(kind, ParagraphKind::SectionHeading { .. } | ParagraphKind::PointHeading { .. } | ParagraphKind::PointLabel);
        let heading = matches!(kind, ParagraphKind::SectionHeading { .. } | ParagraphKind::PointHeading { .. } | ParagraphKind::PointLabel);
        let centred = heading && lines.first().is_some_and(|line| self.frame.centred(line));
        self.out.push(Paragraph { kind, text, number, bold, indent_left, indent_first, line_spacing, centred, decided_break: false });
        self.rects.push(self.rect);
        self.members.push(lines.iter().map(|line| crate::page_layout::Rect::new(line.left, line.top, line.right, line.bottom)).collect());
        self.after_point_label = kind == ParagraphKind::PointLabel;
        trace::paragraph(self.out.len().saturating_sub(1), kind, lines);
    }
}

/// The paragraph's indents and line spacing, measured from its lines.
fn geometry(frame: &Frame, lines: &[Placed]) -> (f32, f32, f32) {
    let first = lines.first().map_or(frame.left, |line| line.left);
    // The paragraph's left edge is where its wrapped lines start, so a first line that stands
    // left of them (a list marker outdented from its text) is a hanging indent, not a paragraph
    // set that far out; a one-line paragraph has only its first line to go by.
    let left = lines.iter().skip(1).map(|line| line.left).reduce(f32::min).unwrap_or(first);
    ((left - frame.left).max(0.0), first - left, line_spacing(lines))
}

/// The distance between a paragraph's line tops divided by its line height: 1.0 is single
/// spacing. A one-line paragraph reports 1.0, the spacing it cannot show.
fn line_spacing(lines: &[Placed]) -> f32 {
    let steps = lines.len().saturating_sub(1);
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else { return 1.0 };
    if steps == 0 {
        return 1.0;
    }
    let height = lines.iter().map(|line| line.height()).sum::<f32>() / lines.len() as f32;
    if !(height.is_finite() && height > 0.0) {
        return 1.0;
    }
    (last.top - first.top) / steps as f32 / height
}

/// Gives each section heading the level its size clusters into.
fn assign_levels(paragraphs: &mut [Paragraph], sections: &[(usize, f32, bool)]) {
    let heights: Vec<f32> = sections.iter().map(|(_, height, _)| *height).collect();
    let levels = heading_levels(&heights);
    // Court papers set their headings in the body's size and tell them apart by dress: a centred
    // heading stands above one at the margin. Where both occur the margin ones go one level
    // deeper, within their size's own level.
    let any_centred = sections.iter().any(|(_, _, centred)| *centred);
    for (index, height, centred) in sections {
        if let Some(Paragraph { kind: ParagraphKind::SectionHeading { level }, .. }) = paragraphs.get_mut(*index) {
            let base = level_for(&levels, *height);
            *level = if any_centred && !*centred { base.saturating_add(1).min(9) } else { base };
        }
    }
}

/// One level per distinct heading size: the tallest is level 2 (the legal exemplars' Heading 2)
/// and each smaller size one level deeper, capped at Word's nine.
fn heading_levels(heights: &[f32]) -> Vec<(f32, u8)> {
    let mut sorted = heights.to_vec();
    sorted.sort_by(|a, b| b.total_cmp(a));
    let mut clusters: Vec<(f32, u8)> = Vec::new();
    for height in sorted {
        let same_cluster = clusters.last().is_some_and(|(representative, _)| font_agrees(*representative, height));
        if same_cluster {
            continue;
        }
        let level = (2 + clusters.len()).min(9) as u8;
        clusters.push((height, level));
    }
    clusters
}

/// The level of a heading of `height`: the cluster it falls in, or 2 when it matches none.
fn level_for(levels: &[(f32, u8)], height: f32) -> u8 {
    levels.iter().find(|(representative, _)| font_agrees(*representative, height)).map_or(2, |(_, level)| *level)
}

/// Letters the point headings A, B, C … as one sibling list across the paragraphs given.
fn letter_points(paragraphs: &mut [Paragraph]) {
    let mut next = 0usize;
    for paragraph in paragraphs {
        if let ParagraphKind::PointHeading { letter } = &mut paragraph.kind {
            *letter = (b'A' + (next % 26) as u8) as char;
            next += 1;
        }
    }
}

/// TEMPORARY diagnostic: what each decision of the synthesizer was made from.
mod trace {
    use super::{
        EDGE_SHARE, Frame, LINE_GAP, PITCH_SHARE, ParagraphKind, Placed, Role, capitals_line, capitals_word, close, ended, ends_sentence,
        font_agrees, opens_item, opens_paragraph, returns_to_hang, role_of, room_for_next_word, steps_left, trace_line, trace_on, wrapped_into,
    };

    pub(super) fn frame(frame: &Frame) {
        trace_line(format_args!(
            "frame left={:.2} right={:.2} body_height={:.2} pitch={:.2} document_edges={:?}",
            frame.left, frame.right, frame.body_height, frame.pitch, frame.document_edges
        ));
    }

    fn line_facts(name: &str, line: &Placed) {
        let measure = |value: Option<f32>| value.map_or_else(|| "unknown".to_string(), |v| format!("{v:.2}"));
        trace_line(format_args!(
            "  {name} box=({:.2},{:.2},{:.2},{:.2}) first_word={} word_space={} column={:?} stack_right={:?} blank_above={} \
             at_neighbour_edge={} all_bold={} any_bold={} text={:?}",
            line.left,
            line.top,
            line.right,
            line.bottom,
            measure(line.first_word),
            measure(line.word_space),
            line.column,
            line.stack_right,
            line.blank_above,
            line.at_neighbour_edge,
            line.all_bold,
            line.any_bold,
            line.text
        ));
    }

    /// The edges `room_for_next_word` chooses among, and the one it takes.
    fn room(prev: &Placed, line: &Placed, frame: &Frame) {
        let space = prev.word_space.unwrap_or(0.25 * prev.height());
        let tolerance = EDGE_SHARE * frame.body_height;
        let right = prev
            .column
            .map(|(_, right)| right)
            .or(prev.stack_right)
            .into_iter()
            .chain([frame.right])
            .chain(frame.document_edges.iter().copied())
            .filter(|edge| *edge >= prev.right - tolerance)
            .reduce(f32::min)
            .unwrap_or(frame.right);
        trace_line(format_args!(
            "  room column_right={:?} stack_right={:?} page_right={:.2} document={:?} tolerance={tolerance:.2} chosen={right:.2} \
             room={:.2} needs={:?} space={space:.2}",
            prev.column.map(|(_, right)| right),
            prev.stack_right,
            frame.right,
            frame.document_edges,
            right - prev.right,
            line.first_word.map(|word| word + space),
        ));
    }

    fn arm(first: &Placed, prev: &Placed, line: &Placed, frame: &Frame) -> &'static str {
        if prev.all_bold && !line.any_bold {
            return "bold-line-then-plain";
        }
        let (prev_role, line_role) = (role_of(prev, frame), role_of(line, frame));
        let heading_like = |role: Role| matches!(role, Role::Heading | Role::Label);
        if matches!(role_of(first, frame), Role::Plain | Role::Numbered(_))
            && (heading_like(line_role) || heading_like(prev_role))
            && matches!(line_role, Role::Plain | Role::Heading | Role::Label)
            && !(line.all_bold && !prev.any_bold)
            && wrapped_into(prev, line, frame)
        {
            return "capitals-inside-body";
        }
        match (prev_role, line_role) {
            (Role::Numbered(_) | Role::Plain, Role::Plain) => "body",
            (Role::Heading | Role::Label, Role::Plain) => "heading-last-word",
            (Role::Heading | Role::Label, Role::Heading | Role::Label) => "heading-wrap",
            _ => "other-never-joins",
        }
    }

    pub(super) fn pair(first: &Placed, prev: &Placed, line: &Placed, frame: &Frame, result: bool) {
        if !trace_on() {
            return;
        }
        let word = |text: &str, last: bool| {
            let mut words = text.split_whitespace();
            if last { words.next_back().unwrap_or_default().to_string() } else { words.next().unwrap_or_default().to_string() }
        };
        trace_line(format_args!(
            "pair prev_last={:?} line_first={:?} first_line_first={:?} arm={} result={}",
            word(&prev.text, true),
            word(&line.text, false),
            word(&first.text, false),
            arm(first, prev, line, frame),
            if result { "JOIN" } else { "CUT" }
        ));
        line_facts("prev", prev);
        line_facts("line", line);
        room(prev, line, frame);
        trace_line(format_args!(
            "  short={} room_for_next_word={} ended={} close={} opens_paragraph={} opens_item={} returns_to_hang={} steps_left={}",
            frame.short(prev),
            room_for_next_word(prev, line, frame),
            ended(prev, line, frame),
            close(prev, line, frame),
            opens_paragraph(prev, line, frame),
            opens_item(first, prev, line, frame),
            returns_to_hang(first, prev, line, frame),
            steps_left(first, prev, line, frame),
        ));
        trace_line(format_args!(
            "  roles first={:?} prev={:?} line={:?} wrapped_into={} ends_sentence={} font_agrees={} capitals_prev={} capitals_line={} \
             capitals_word={} gap={:.2} max_gap={:.2} top_step={:.2} max_step={:.2}",
            role_of(first, frame),
            role_of(prev, frame),
            role_of(line, frame),
            wrapped_into(prev, line, frame),
            ends_sentence(&prev.text),
            font_agrees(prev.height(), line.height()),
            capitals_line(&prev.text),
            capitals_line(&line.text),
            capitals_word(&line.text),
            line.top - prev.bottom,
            LINE_GAP * line.height(),
            line.top - prev.top,
            PITCH_SHARE * frame.pitch,
        ));
    }

    pub(super) fn caption(lines: &[Placed], start: usize, index: usize, continued: bool, frame: &Frame) {
        let prev = index.checked_sub(1).and_then(|before| lines.get(before));
        let (Some(first), Some(prev), Some(line)) = (lines.get(start), prev, lines.get(index)) else { return };
        let evaluated = matches!(role_of(first, frame), Role::Plain | Role::Numbered(_));
        trace_line(format_args!(
            "caption step continues_evaluated={evaluated} first_role={:?} continued={continued} prev={:?} line={:?}",
            role_of(first, frame),
            prev.text,
            line.text
        ));
        if !evaluated {
            line_facts("prev", prev);
            line_facts("line", line);
            room(prev, line, frame);
        }
    }

    pub(super) fn caption_paragraph(id: usize, ended_before: bool) {
        trace_line(format_args!("caption paragraph id={id} decided_break={ended_before}"));
    }

    pub(super) fn paragraph(id: usize, kind: ParagraphKind, lines: &[Placed]) {
        let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        trace_line(format_args!("paragraph id={id} kind={kind:?} lines={text:?}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Word;
    use crate::page_layout::Rect;

    /// The body column of the fixture pages: a US Letter page's text block, in image pixels.
    const LEFT: f32 = 100.0;
    const BODY: f32 = 12.0;
    /// A body line wide enough to set the column's right edge.
    const BODY_LINE: &str = "Plaintiff submits this memorandum of law in support of the";

    /// `text` as one line of words starting at (`left`, `top`), `height` pixels tall, each word
    /// about as wide as its letters, as a recogniser reports them.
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

    /// The right edge of a line of words.
    fn right_edge(words: &[Word]) -> f32 {
        words.iter().map(|word| word.rect[2]).fold(0.0, f32::max)
    }

    /// `text` as a line centred on the column that ends at `column_right`.
    fn centred(text: &str, top: f32, height: f32, column_right: f32) -> Vec<Word> {
        let mut words = words_at(text, 0.0, top, height);
        let shift = LEFT + (column_right - LEFT - right_edge(&words)) / 2.0;
        for word in &mut words {
            word.rect[0] += shift;
            word.rect[2] += shift;
        }
        words
    }

    fn line_box(line: &Line) -> Rect {
        line.words
            .iter()
            .map(|word| Rect::new(word.rect[0], word.rect[1], word.rect[2], word.rect[3]))
            .reduce(Rect::union)
            .unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0))
    }

    /// One region of a fixture page, with its box measured from its lines.
    fn region(kind: RegionKind, order: usize, lines: Vec<Vec<Word>>) -> Region {
        let lines: Vec<Line> = lines.into_iter().map(|words| Line { words }).collect();
        let rect = lines.iter().map(line_box).reduce(Rect::union).unwrap_or(Rect::new(0.0, 0.0, 0.0, 0.0));
        Region { kind, rect, lines, order }
    }

    /// A first page of a New York filing: a court stamp, the caption, body text, a section
    /// heading, a numbered paragraph, a point and its heading, body text, a signature block and
    /// an exhibit label. No client document: every word is written here.
    fn legal_regions() -> Vec<Region> {
        let body = words_at(BODY_LINE, LEFT, 240.0, BODY);
        let right = right_edge(&body);
        vec![
            region(RegionKind::Header, 0, vec![words_at("RECEIVED NYSCEF: 07/22/2026", LEFT, 16.0, BODY)]),
            region(
                RegionKind::Caption,
                1,
                vec![
                    words_at("SUPREME COURT OF THE STATE OF NEW YORK", LEFT, 72.0, BODY),
                    words_at("COUNTY OF NEW YORK", LEFT, 90.0, BODY),
                    words_at("JOHN DOE,", LEFT, 108.0, BODY),
                    words_at("Plaintiff,", 144.0, 126.0, BODY),
                    words_at("- against -", LEFT, 144.0, BODY),
                    words_at("JANE ROE,", LEFT, 162.0, BODY),
                    words_at("Defendant.", 144.0, 180.0, BODY),
                ],
            ),
            region(RegionKind::Text, 2, vec![body, words_at("of the motion and asks the Court to grant it.", LEFT, 258.0, BODY)]),
            region(RegionKind::Text, 3, vec![centred("THE COMPLAINT FAILS TO STATE A CLAIM", 300.0, 18.0, right)]),
            region(RegionKind::ListItem, 4, vec![words_at("1. First point of the argument", LEFT, 340.0, BODY)]),
            region(RegionKind::Text, 5, vec![words_at("POINT II", LEFT, 370.0, BODY)]),
            region(RegionKind::Text, 6, vec![centred("THE COURT LACKS JURISDICTION", 390.0, 18.0, right)]),
            region(RegionKind::Text, 7, vec![words_at("The complaint pleads no facts.", LEFT, 430.0, BODY)]),
            region(RegionKind::Signature, 8, vec![words_at("Dated: July 22, 2026", LEFT, 500.0, BODY)]),
            region(RegionKind::Exhibit, 9, vec![words_at("Exhibit A", LEFT, 560.0, BODY)]),
        ]
    }

    #[test]
    fn legal_lines_become_lists_headings_and_blocks() {
        let paragraphs = synthesize(&legal_regions());
        assert!(matches!(paragraphs[0].kind, ParagraphKind::HeaderFooterBlock));
        assert!(paragraphs.iter().any(|p| matches!(p.kind, ParagraphKind::Numbered(_))));
        assert!(paragraphs.iter().any(|p| matches!(p.kind, ParagraphKind::PointLabel)));
        assert!(paragraphs.iter().any(|p| matches!(p.kind, ParagraphKind::SectionHeading { level: 2 })));
        assert!(paragraphs.iter().any(|p| matches!(p.kind, ParagraphKind::Signature)));
        assert!(!paragraphs.iter().any(|p| p.text.starts_with("1.")));
    }

    /// A paragraph in which every line starts with a number is several list items, not one.
    #[test]
    fn a_paragraph_whose_lines_all_number_is_several_list_items() {
        let region = region(
            RegionKind::Text,
            0,
            vec![
                words_at("1. The first allegation.", LEFT, 200.0, BODY),
                words_at("2. The second allegation.", LEFT, 218.0, BODY),
                words_at("3. The third allegation.", LEFT, 236.0, BODY),
            ],
        );
        let paragraphs = synthesize(&[region]);
        assert_eq!(paragraphs.len(), 3, "{paragraphs:?}");
        assert!(paragraphs.iter().all(|p| p.kind == ParagraphKind::Numbered(Decimal)), "{paragraphs:?}");
        let numbers: Vec<Option<u32>> = paragraphs.iter().map(|p| p.number).collect();
        assert_eq!(numbers, vec![Some(1), Some(2), Some(3)]);
        assert!(paragraphs.iter().all(|p| p.text.starts_with("The ")), "{paragraphs:?}");
    }

    /// Two lines wider than the lines the tests below look at, which set the column's right edge a
    /// few words past them: a line that ends partway across the column has room for another word.
    fn wide_lines(top: f32) -> Vec<Vec<Word>> {
        let wide = |top: f32| words_at(&format!("{BODY_LINE} and so on and so on"), LEFT, top, BODY);
        vec![wide(top), wide(top + 18.0)]
    }

    /// A line that opens with a typed item marker opens an item, whatever the line before it, once
    /// that line ended its item (it stops short of the right edge, so the writer broke it):
    /// items of one indent are not one paragraph, while a line that starts
    /// with a name or a year in brackets is a wrapped line.
    #[test]
    fn a_line_led_by_an_item_marker_opens_a_paragraph() {
        let item = |marker: &str, top: f32| words_at(&format!("{marker} {BODY_LINE};"), LEFT, top, BODY);
        let mut rows = wide_lines(164.0);
        rows.extend([item("(a)", 200.0), item("(b)", 218.0), item("(iv)", 236.0), item("3)", 254.0)]);
        let items = synthesize(&[region(RegionKind::Text, 0, rows)]);
        assert_eq!(items.len(), 4, "{items:?}");
        let wrapped = |start: &str| {
            synthesize(&[region(
                RegionKind::Text,
                0,
                vec![words_at(BODY_LINE, LEFT, 200.0, BODY), words_at(&format!("{start} said so"), LEFT, 218.0, BODY)],
            )])
            .len()
        };
        for start in ["Dr.", "J.", "(2021)", "(a name)", "a."] {
            assert_eq!(wrapped(start), 1, "{start}");
        }
        // A bracketed number after a word that leaves the sentence open goes on with it where the line
        // before wrapped (it runs to the edge, so the number would not have fitted); after the end of an
        // item (`; and`) that stops partway, with room for it, it opens the next.
        let top = |line: &str, top: f32| words_at(line, LEFT, top, BODY);
        let after = |end: &str, start: &str| {
            let mut rows = wide_lines(164.0);
            rows.extend([top(&format!("{BODY_LINE} {end}"), 200.0), top(&format!("{start} days said so the item ran on and on and on"), 218.0)]);
            synthesize(&[region(RegionKind::Text, 0, rows)]).len()
        };
        // The line before is the widest on the page, so it runs to the edge and wrapped.
        let wrapped_before = |end: &str, start: &str| {
            let rows = vec![top(&format!("{BODY_LINE} {end}"), 200.0), top(&format!("{start} days said so the item ran on and on and on"), 218.0)];
            synthesize(&[region(RegionKind::Text, 0, rows)]).len()
        };
        assert_eq!(wrapped_before("thirty", "(30)"), 1);
        assert_eq!(wrapped_before("one", "(1)"), 1);
        assert_eq!(after("; and", "(3)"), 2);
        assert_eq!(after("or", "(b)"), 2);
        assert_eq!(after("filed:", "(1)"), 2);
        // A lower case letter and a full stop open an item after one that ended, an initial does not,
        // and a bullet opens one after anything.
        assert_eq!(after("; and", "b."), 2);
        assert_eq!(wrapped_before("filed by;", "J."), 1);
        assert_eq!(after("thirty", "\u{2022}"), 2);
        assert_eq!(after("thirty", "\u{F0B7}"), 2);
        // A full stop after an abbreviation that names the number after it ends no item: that number
        // is the one it names, even alone on a line (the line before runs to the edge). After a
        // sentence's end that stops partway it opens the next item.
        let lone = |end: &str, wide: bool| {
            let mut rows = if wide { wide_lines(164.0) } else { Vec::new() };
            rows.extend([words_at(&format!("{BODY_LINE} {end}"), LEFT, 200.0, BODY), words_at("2.", LEFT, 218.0, BODY)]);
            synthesize(&[region(RegionKind::Text, 0, rows)]).len()
        };
        for end in ["Action No.", "Index Nos.", "Vol.", "at p.", "at pp.", "para.", "Art.", "(No."] {
            assert_eq!(lone(end, false), 1, "{end}");
        }
        for end in ["filed.", "denied.", "a motion.", "; and", "filed:"] {
            assert_eq!(lone(end, true), 2, "{end}");
        }
    }

    /// A line ends its item only where the writer broke it. A line that runs to the column's right
    /// edge wrapped: the marker on the next line
    /// is the sentence going on, whatever the wrapped line ends in. A line that stops partway across
    /// has room for that word, so the writer ended it and the marker opens an item.
    #[test]
    fn a_marker_after_a_wrapped_line_is_the_sentence_going_on() {
        let right = right_edge(&words_at(BODY_LINE, LEFT, 0.0, BODY));
        let edge = |text: &str, left: f32, top: f32| fitted(text, left, right, top);
        // (the line before's end, the next line, how many paragraphs the lines make when the line
        // before runs to the edge, and when it stops 60 short of it)
        for (end, next, wrapped, partway) in [
            ("of the motion and asks the Court;", "(2) of the motion", 1, 2),
            ("of the motion and asks the Court; and", "(b) of the motion", 1, 2),
            ("of the motion and asks the Court:", "(1) of the motion", 1, 2),
            ("of the motion and asks the Court.", "2.", 1, 2),
            ("of the motion and asks the Court;", "b.", 1, 2),
        ] {
            // A first line indented, then lines at the margin, as a paragraph sets them.
            // The line before stands at the edge (0 short, against EDGE_SHARE * BODY = 6) or stops 60
            // short of it: past that tolerance, and still past SHORT_LINE of the column (0.75 of 356
            // is 267; the line ends at 296), so `continues` reaches `opens_item` and it decides.
            let before = |fit: bool| {
                let last = if fit { edge(end, LEFT, 218.0) } else { fitted(end, LEFT, right - 60.0, 218.0) };
                let rows =
                    vec![edge("Plaintiff submits this memorandum of law in support", LEFT + 36.0, 200.0), last, words_at(next, LEFT, 236.0, BODY)];
                synthesize(&[region(RegionKind::Text, 0, rows)]).len()
            };
            assert_eq!(before(true), wrapped, "{end} / {next}: runs to the edge");
            assert_eq!(before(false), partway, "{end} / {next}: stops partway");
        }
    }

    /// A line at the column's edge ends its item when the next line opens with the marker that follows
    /// the one its paragraph opened with: an item can fill its last line or overrun it. Where the
    /// paragraph opened with ordinary words, or the marker is not the successor, it wrapped.
    #[test]
    fn the_next_marker_after_an_item_at_the_edge_opens_an_item() {
        let rows = |first: &str, next: &str, over: f32| {
            let right = right_edge(&wide_lines(0.0)[0]);
            let mut rows = wide_lines(164.0);
            // An item that stops 60 short of the edge (against 6, EDGE_SHARE * BODY, and past 0.75 of the
            // column), which ends the paragraph the lines above make; then an item that runs to the edge.
            rows.push(words_at("of the motion and asks the court to grant the relief sought;", LEFT, 200.0, BODY));
            rows.push(fitted(first, LEFT, right + over, 218.0));
            rows.push(words_at(next, LEFT, 236.0, BODY));
            synthesize(&[region(RegionKind::Text, 0, rows)]).len()
        };
        let item = |marker: &str| format!("{marker} of the motion and asks the court;");
        // Two paragraphs when the next line is no successor (the lines above; the item and the line that
        // wrapped into it), three when it opens the next item.
        for (marker, next, successor) in [
            ("(c)", "(d) of the motion", "(x) of the motion"),
            ("(iv)", "(v) of the motion", "(vi) of the motion"),
            ("2.", "3.", "7."),
            ("3)", "4) of the motion", "6) of the motion"),
            ("b.", "c.", "d."),
        ] {
            // The item runs to the edge, or 4 past it (a list with an indent of its own).
            for over in [0.0, 4.0] {
                assert_eq!(rows(&item(marker), next, over), 3, "{marker} then {next}, over {over}");
                assert_eq!(rows(&item(marker), successor, over), 2, "{marker} then {successor}, over {over}");
            }
        }
        // A paragraph that opened with ordinary words has no list to continue: one paragraph.
        // (The item above it stops partway, so it ended the paragraph before: two, not one.)
        assert_eq!(rows("of the motion and asks the court;", "(2) of the motion", 0.0), 2);
    }

    /// A heading keeps one case style across a line break: a line of capitals followed by a line in
    /// mixed case is a heading and its subtitle, not a wrapped heading, however the two are set;
    /// two lines of capitals, or two of title case at different lengths, are one heading.
    #[test]
    fn a_heading_changing_case_style_at_a_line_break_is_two_headings() {
        let body = words_at(BODY_LINE, LEFT, 200.0, BODY);
        let right = right_edge(&body);
        // (the first line, the line under it, how many headings they make)
        for (first, second, headings) in [
            ("THE FIRST SECTION OF THE ESSAY", "(and its parts)", 2),
            ("THE FIRST SECTION OF THE ESSAY", "(AND ITS PARTS)", 1),
            ("THE FIRST SECTION OF THE ESSAY AND ITS MANY PARTS", "AND ITS PARTS", 1),
            ("The First Section of the Essay", "and Its Parts", 1),
        ] {
            let region = region(
                RegionKind::Text,
                0,
                vec![
                    body.clone(),
                    words_at(BODY_LINE, LEFT, 218.0, BODY),
                    centred(first, 254.0, BODY, right),
                    centred(second, 272.0, BODY, right),
                    words_at(BODY_LINE, LEFT, 308.0, BODY),
                ],
            );
            let paragraphs = synthesize(&[region]);
            let found = paragraphs.iter().filter(|p| matches!(p.kind, ParagraphKind::SectionHeading { .. })).count();
            assert_eq!(found, headings, "{first} / {second}: {paragraphs:?}");
        }
    }

    /// A line of capitals in the middle of a paragraph is the typeface of its text (a name, a
    /// caption), not a heading: a line that wrapped into it, and the line after it, go on with it. A
    /// heading after a paragraph's short last line is set apart, and opens its own paragraph.
    #[test]
    fn a_line_of_capitals_that_a_wrapped_line_runs_into_is_no_heading() {
        let body = words_at(BODY_LINE, LEFT, 200.0, BODY);
        let right = right_edge(&body);
        let paragraphs = synthesize(&[region(
            RegionKind::Text,
            0,
            vec![
                fitted("ALPHA BETA a/k/a GAMMA DELTA EPSILON", LEFT, right, 218.0),
                fitted("ZETA ETA THETA IOTA KAPPA", LEFT, right, 236.0),
                words_at("LAMBDA MU a/k/a NU", LEFT, 254.0, BODY),
            ],
        )]);
        assert_eq!(paragraphs.len(), 1, "{paragraphs:?}");
        assert_eq!(paragraphs[0].kind, ParagraphKind::Body, "{paragraphs:?}");
        let after_short_last_line = synthesize(&[region(
            RegionKind::Text,
            0,
            vec![
                words_at(BODY_LINE, LEFT, 200.0, BODY),
                words_at(BODY_LINE, LEFT, 218.0, BODY),
                words_at("of the motion", LEFT, 236.0, BODY),
                words_at("ZETA ETA THETA", LEFT, 254.0, BODY),
            ],
        )]);
        assert_eq!(after_short_last_line.len(), 2, "{after_short_last_line:?}");
        assert!(matches!(after_short_last_line[1].kind, ParagraphKind::SectionHeading { .. }), "{after_short_last_line:?}");
    }

    /// A label at the margin with its text at a tab stop hangs it as a list marker does: the wrapped
    /// lines stand at the text, and are the paragraph's, not a first-line indent's next paragraph. A
    /// paragraph indented on its first line, with no label, and a next line at the margin is one.
    #[test]
    fn a_label_and_its_text_hang_like_a_marker() {
        let right = right_edge(&words_at(BODY_LINE, LEFT, 0.0, BODY));
        let above = || vec![words_at(BODY_LINE, LEFT, 164.0, BODY), words_at("of the motion", LEFT, 182.0, BODY)];
        for label in ["Re:", "RE:", "cc:", "From:"] {
            let mut first = words_at(label, LEFT, 200.0, BODY);
            first.extend(fitted("of the motion and asks the court to grant", LEFT + 36.0, right, 200.0));
            let mut rows = above();
            rows.extend([
                first,
                fitted("of the motion and asks the court to grant", LEFT + 36.0, right, 218.0),
                words_at("of the motion", LEFT + 36.0, 236.0, BODY),
            ]);
            let paragraphs = synthesize(&[region(RegionKind::Text, 0, rows)]);
            assert_eq!(paragraphs.len(), 2, "{label}: {paragraphs:?}");
        }
        let mut rows = above();
        rows.extend([
            fitted("of the motion and asks the court to grant", LEFT + 36.0, right, 200.0),
            fitted("of the motion and asks the court to grant", LEFT, right, 218.0),
        ]);
        assert_eq!(synthesize(&[region(RegionKind::Text, 0, rows)]).len(), 2);
        // Without a label, a line 36 right of the one before opens a paragraph.
        let mut rows = above();
        rows.extend([
            fitted("of the motion and asks the court to grant", LEFT, right, 200.0),
            fitted("of the motion and asks the court to grant", LEFT + 36.0, right, 218.0),
        ]);
        assert_eq!(synthesize(&[region(RegionKind::Text, 0, rows)]).len(), 3);
    }

    /// A marker-led paragraph's lines stand at its text, at its marker or back at the column's left
    /// edge; a line left of the marker anywhere else is not the item's. A numbered paragraph with its
    /// marker at a first-line indent and its wrapped lines at the margin is one paragraph, whatever
    /// its wrapped lines end in.
    #[test]
    fn a_line_left_of_an_items_marker_and_off_the_margin_is_not_the_items() {
        let right = right_edge(&words_at(BODY_LINE, LEFT, 0.0, BODY));
        let above = || vec![words_at(BODY_LINE, LEFT, 164.0, BODY), words_at("of the motion", LEFT, 182.0, BODY)];
        let text = "of the motion and asks the court to grant it.";
        let count = |rows: Vec<Vec<Word>>| {
            let mut all = above();
            all.extend(rows);
            synthesize(&[region(RegionKind::Text, 0, all)]).len()
        };
        // A single-line item at 72 in from the margin, then a line at 36 in: neither the margin, the
        // marker nor the text.
        let item = |marker: &str| fitted(&format!("{marker} {text}"), LEFT + 72.0, right, 200.0);
        let next = || words_at("I submit the motion and the court", LEFT + 36.0, 218.0, BODY);
        assert_eq!(count(vec![item("d."), next()]), 3);
        assert_eq!(count(vec![item(""), next()]), 2, "no marker: the wrap of an indented first line");
        // The marker at a first-line indent, the wrapped lines at the margin, one of them ending a
        // sentence 10 short of the edge (past the edge tolerance of 6).
        let numbered = vec![
            fitted(&format!("d. {text}"), LEFT + 36.0, right, 200.0),
            fitted(text, LEFT, right - 10.0, 218.0),
            words_at("of the motion", LEFT, 236.0, BODY),
        ];
        assert_eq!(count(numbered), 2);
    }

    /// Lines at `tops`, 13 tall (a text line's box is taller than the leading of single-spaced type),
    /// each `BODY_LINE` but the last, which is short.
    fn spaced_lines(tops: &[f32]) -> Vec<Vec<Word>> {
        let last = tops.len().saturating_sub(1);
        tops.iter().enumerate().map(|(at, top)| words_at(if at == last { "of the motion" } else { BODY_LINE }, LEFT, *top, 13.0)).collect()
    }

    /// Space left between two lines (a blank line, space after a paragraph) sets them a paragraph
    /// apart even where the boxes' gap is under 1.2 line heights; the line spacing around it is the
    /// reference, so a double-spaced body, whose steps are all equal, is one paragraph, and a
    /// single-spaced block among double-spaced lines is judged by the lines around it.
    #[test]
    fn space_left_between_lines_is_a_paragraph_apart() {
        let count = |tops: &[f32]| synthesize(&[region(RegionKind::Text, 0, spaced_lines(tops))]).len();
        // Single spaced at 16, then 10 of space after the third line: gap 13 under 15.6 (1.2 x 13).
        assert_eq!(count(&[200.0, 216.0, 232.0, 258.0, 274.0]), 2);
        // Lines at a steady pitch of 16 are one paragraph, at 32 (double spaced) too.
        assert_eq!(count(&[200.0, 216.0, 232.0, 248.0, 264.0]), 1);
        assert_eq!(count(&[200.0, 232.0, 264.0, 296.0, 328.0]), 1);
        // A single-spaced block over a double-spaced body: the step between them is more than
        // the lines on either side stand apart, so they are two paragraphs, and the body is one.
        assert_eq!(count(&[150.0, 166.0, 208.0, 240.0, 272.0, 304.0]), 2);
    }

    /// A table cell has an edge of its own, the text beside it: the lines of a party's name wrapped
    /// there are short of the page's column, yet each ran into the next. A court line above them across
    /// a blank line, "Plaintiff," below, and the cell beside are other paragraphs. With nothing beside
    /// the lines, they are an address's lines and each stays a paragraph.
    #[test]
    fn a_cells_wrapped_name_is_one_paragraph() {
        let cell = |text: &str, right: f32, top: f32| fitted(text, LEFT + 5.0, LEFT + right, top);
        let rows = |names: [(&str, f32); 4], beside: bool| {
            let mut rows = vec![words_at("SUPREME COURT OF THE STATE", LEFT, 100.0, 13.0)];
            rows.extend(names.iter().enumerate().map(|(at, (text, right))| cell(text, *right, 126.0 + 16.0 * at as f32)));
            rows.push(words_at("Plaintiff,", LEFT + 5.0, 200.0, 13.0));
            if beside {
                rows.push(words_at("Index No. 12345", LEFT + 235.0, 126.0, 13.0));
            }
            // The page's body: lines to the column's full width, the last short.
            rows.extend([252.0, 268.0, 284.0].map(|top| words_at(BODY_LINE, LEFT, top, 13.0)));
            rows.push(words_at("of the motion", LEFT, 300.0, 13.0));
            synthesize(&[region(RegionKind::Text, 0, rows)])
        };
        // The cell runs from 105 to the text beside it at 335, so the threshold is 277 (against 389 for
        // the page's column): line 1 ends at 311, 11 short of lines 2 and 3, and none of the three is
        // short. The lines share an edge here, but the measure does not need one.
        let names = [
            ("NORTHWIND HARBOR a/k/a VENTURES ELM", 211.0),
            ("a/k/a WILLOW BRIDGEWATER COPPER", 220.0),
            ("LANTERN MAPLE RIVER STONE", 222.0),
            ("a/k/a OAK FIELD, INC.,", 150.0),
        ];
        let paragraphs = rows(names, true);
        let texts: Vec<&str> = paragraphs.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(paragraphs.len(), 5, "{texts:?}");
        assert!(texts[1].starts_with("NORTHWIND") && texts[1].ends_with("INC.,"), "{texts:?}");
        // Lines that share no edge are as much a column: its edge is the text beside it.
        let ragged = [
            ("NORTHWIND HARBOR a/k/a VENTURES ELM", 215.0),
            ("a/k/a WILLOW BRIDGEWATER", 190.0),
            ("LANTERN MAPLE RIVER STONE", 225.0),
            ("a/k/a OAK", 100.0),
        ];
        assert_eq!(rows(ragged, true).len(), 5);
        // The same lines with nothing beside them are judged against the page: each is short.
        let alone = rows(names, false);
        assert_eq!(alone.len(), 7, "{alone:?}");
    }

    /// A caption's cell is judged by the rules body text is: a party's name wrapped in its cell is one
    /// paragraph (the cell ends where the text beside it begins), while the lines that open with
    /// capitals above it, a court's name and a district's, each stay a paragraph, and so does the line
    /// set at the right. With no cell beside the name its lines are each short of the page's column.
    #[test]
    fn a_caption_cells_wrapped_name_is_one_paragraph() {
        let rows = |beside: bool| {
            let mut regions = vec![region(
                RegionKind::Caption,
                0,
                vec![
                    words_at("FIRST DIVISION OF THE REGION", LEFT, 100.0, 13.0),
                    words_at("DISTRICT OF ORCHARD", LEFT, 116.0, 13.0),
                    fitted("ALDER BRIGHTON and MARCUS", LEFT + 5.0, LEFT + 200.0, 132.0),
                    fitted("PEMBROKE as Keepers of the Hall of", LEFT + 5.0, LEFT + 215.0, 148.0),
                    words_at("CLEMENT HARROW,", LEFT + 5.0, 164.0, BODY),
                    words_at("Applicant,", LEFT + 180.0, 180.0, 13.0),
                ],
            )];
            let mut order = 1;
            if beside {
                regions.push(region(
                    RegionKind::CaptionColumn,
                    order,
                    vec![words_at("Ref. No. 12345", LEFT + 235.0, 132.0, 13.0), words_at("NOTICE OF THE MEETING", LEFT + 235.0, 164.0, 13.0)],
                ));
                order += 1;
            }
            let mut body: Vec<Vec<Word>> = [260.0, 276.0, 292.0].iter().map(|top| words_at(BODY_LINE, LEFT, *top, 13.0)).collect();
            body.push(words_at("of the motion", LEFT, 308.0, 13.0));
            regions.push(region(RegionKind::Text, order, body));
            synthesize(&regions).into_iter().map(|p| p.text).collect::<Vec<String>>()
        };
        let name = "ALDER BRIGHTON and MARCUS PEMBROKE as Keepers of the Hall of CLEMENT HARROW,";
        let texts = rows(true);
        assert!(texts.iter().any(|t| t == name), "{texts:?}");
        assert!(texts.iter().any(|t| t == "FIRST DIVISION OF THE REGION") && texts.iter().any(|t| t == "DISTRICT OF ORCHARD"), "{texts:?}");
        assert!(texts.iter().any(|t| t == "Applicant,"), "{texts:?}");
        let alone = rows(false);
        assert!(!alone.iter().any(|t| t == name) && alone.iter().any(|t| t == "ALDER BRIGHTON and MARCUS"), "{alone:?}");
    }

    /// A ragged address block alone on the page has nothing beside it: its lines are short of the
    /// page's column, and each is a paragraph.
    #[test]
    fn an_address_block_alone_stays_one_paragraph_a_line() {
        let mut rows: Vec<Vec<Word>> = [100.0, 116.0, 132.0].iter().map(|top| words_at(BODY_LINE, LEFT, *top, 13.0)).collect();
        rows.push(words_at("of the motion", LEFT, 148.0, 13.0));
        let address = ["12 Maple Street", "Suite 400", "Brookfield Town", "New York 11556", "United States"];
        rows.extend(address.iter().enumerate().map(|(at, text)| words_at(text, LEFT, 200.0 + 16.0 * at as f32, 13.0)));
        let paragraphs = synthesize(&[region(RegionKind::Text, 0, rows)]);
        assert_eq!(paragraphs.len(), 6, "{paragraphs:?}");
    }

    /// A line wraps only because the next word did not fit, so one the next line's first word would
    /// have fitted on was ended by its writer, wherever it stops: lines of an address at 85 to 95 percent
    /// of the column, each followed by a short word, are a paragraph each. The room left after a
    /// wrapped line is narrower than the next word, so a ragged paragraph's lines are one, and a name
    /// in a cell, 42 points short of the text beside it with a six letter word next, is one.
    #[test]
    fn a_line_ends_where_the_next_word_would_have_fitted() {
        let right = right_edge(&words_at(BODY_LINE, LEFT, 0.0, BODY));
        let above = || {
            let mut rows: Vec<Vec<Word>> = [100.0, 116.0, 132.0].iter().map(|top| words_at(BODY_LINE, LEFT, *top, BODY)).collect();
            rows.push(words_at("of the motion", LEFT, 148.0, BODY));
            rows
        };
        let count = |tail: Vec<Vec<Word>>| {
            let mut rows = above();
            rows.extend(tail);
            synthesize(&[region(RegionKind::Text, 0, rows)]).len()
        };
        // Each address line is past three quarters of the column (so not short), has 62, 47 and 40 points
        // of room, and the next line opens with a word of one or two letters.
        let address = vec![
            fitted("Marlowe Brookfield Supply Company", LEFT, right - 62.0, 200.0),
            fitted("NY 11556 United States Annex", LEFT, right - 47.0, 216.0),
            fitted("Fx 555 0100 and then more here", LEFT, right - 40.0, 232.0),
            words_at("A", LEFT, 248.0, BODY),
        ];
        assert_eq!(count(address), 5);
        // Lines that wrap run to within a word of the edge: the next word is wider than the room.
        let ragged = vec![
            fitted("Plaintiff submits this memorandum of law in", LEFT, right - 8.0, 200.0),
            fitted("support of the motion and asks the Court to", LEFT, right - 3.0, 216.0),
            fitted("grant the relief it seeks and for such", LEFT, right - 12.0, 232.0),
            words_at("other relief.", LEFT, 248.0, BODY),
        ];
        assert_eq!(count(ragged), 2);
        // A name wrapped in a cell: lines end 35 to 42 points short of the text beside the cell, and a
        // word of six or more letters follows each.
        let name = vec![
            fitted("ROSALIND TEMPLE and MARTIN MERIDIAN as", LEFT, LEFT + 250.0, 200.0),
            fitted("TRUSTEES of the Hall of JULIAN THORNE,", LEFT, LEFT + 257.0, 216.0),
            words_at("DOUGLAS THORNE,", LEFT, 232.0, BODY),
            words_at("Ref. No. 12345", LEFT + 292.0, 200.0, BODY),
            words_at("NOTICE OF THE MEETING", LEFT + 292.0, 216.0, BODY),
        ];
        let mut rows = above();
        rows.extend(name);
        let texts: Vec<String> = synthesize(&[region(RegionKind::Text, 0, rows)]).into_iter().map(|p| p.text).collect();
        let joined = "ROSALIND TEMPLE and MARTIN MERIDIAN as TRUSTEES of the Hall of JULIAN THORNE, DOUGLAS THORNE,";
        assert!(texts.iter().any(|text| text == joined), "{texts:?}");
    }

    /// A signature block set from the middle: the next line's first word (26.7 wide) is wider than
    /// the room (26) left after a line ending near the page's edge, so the block's lines wrapped.
    #[test]
    fn a_line_a_word_would_not_have_fitted_on_wrapped_by_the_words_own_width() {
        let word = |text: &str, from: f32, to: f32, top: f32| Word::new(text, [from, top, to, top + BODY], "ocrs");
        let mut rows: Vec<Vec<Word>> = [100.0, 116.0, 132.0].iter().map(|top| fitted(BODY_LINE, LEFT, LEFT + 468.0, *top)).collect();
        rows.push(words_at("of the motion", LEFT, 148.0, BODY));
        let at = LEFT + 216.0;
        rows.push(vec![
            word("Keepers", at, at + 80.0, 200.0),
            word("for", at + 83.0, at + 100.0, 200.0),
            word("Harbor,", at + 103.0, LEFT + 442.0, 200.0),
        ]);
        rows.push(vec![word("and", at, at + 26.7, 216.0), word("Willow", at + 29.7, LEFT + 438.0, 216.0)]);
        rows.push(vec![word("Garden", at, at + 123.0, 232.0)]);
        let texts: Vec<String> = synthesize(&[region(RegionKind::Text, 0, rows)]).into_iter().map(|p| p.text).collect();
        assert!(texts.iter().any(|text| text == "Keepers for Harbor, and Willow Garden"), "{texts:?}");
    }

    /// In a caption's cell, a line with room for the next word ended: the paragraph that follows it
    /// says so, whatever case the lines are set in, and a title with nothing beside it says nothing.
    #[test]
    fn a_cell_line_with_room_for_the_next_word_says_it_ended() {
        let name = "MARLOWE BROOKFIELD SUPPLY COMPANY";
        let regions = [
            region(
                RegionKind::CaptionColumn,
                0,
                vec![
                    fitted(name, LEFT, LEFT + 230.0, 200.0),
                    words_at("LLC,", LEFT, 216.0, BODY),
                    words_at("REF ONE", LEFT + 292.0, 200.0, BODY),
                    words_at("NOTICE OF THE", LEFT + 292.0, 216.0, BODY),
                    words_at("MEETING", LEFT + 292.0, 232.0, BODY),
                ],
            ),
            region(RegionKind::Text, 1, [260.0, 276.0, 292.0].iter().map(|top| words_at(BODY_LINE, LEFT, *top, BODY)).collect()),
        ];
        let paragraphs = synthesize(&regions);
        let flag = |text: &str| paragraphs.iter().find(|p| p.text == text).map(|p| p.decided_break);
        assert_eq!(flag("LLC,"), Some(true), "{paragraphs:?}");
        assert_eq!(flag("MEETING"), Some(false), "{paragraphs:?}");
    }

    /// The text beside a cell begins a gutter past the cell's own edge, which lines set flush right in
    /// the cell show: a line is wrapped or ended against that edge, not against the text beside.
    #[test]
    fn a_cell_line_is_measured_against_the_cells_own_edge_not_the_text_beside() {
        let (edge, beside) = (LEFT + 220.0, LEFT + 231.0);
        let cell = |next: &str| {
            let regions = [
                region(
                    RegionKind::CaptionColumn,
                    0,
                    vec![
                        fitted("Harbor Willow Garden", LEFT, edge - 30.0, 200.0),
                        words_at(next, LEFT, 216.0, BODY),
                        fitted("Keepers,", edge - 60.0, edge, 232.0),
                        fitted("Meadows.", edge - 80.0, edge, 248.0),
                        words_at("REF ONE", beside, 200.0, BODY),
                        words_at("NOTICE", beside, 216.0, BODY),
                    ],
                ),
                region(RegionKind::Text, 1, [290.0, 306.0, 322.0].iter().map(|top| words_at(BODY_LINE, LEFT, *top, BODY)).collect()),
            ];
            synthesize(&regions).into_iter().map(|p| p.text).collect::<Vec<_>>()
        };
        // The next word has room before the text beside and none before the cell's edge: it wrapped.
        let wrapped = cell("Lane, Orchard");
        assert!(wrapped.iter().any(|text| text == "Harbor Willow Garden Lane, Orchard"), "{wrapped:?}");
        // A word that fits before the cell's edge was held back by the writer: the line ended.
        let ended = cell("At Orchard");
        assert!(ended.iter().any(|text| text == "Harbor Willow Garden"), "{ended:?}");
    }

    /// A name in capitals that wraps into mixed case and back is one paragraph of text: a change of
    /// letter case ends nothing, and neither does a short line whose next word is too wide for it.
    /// A line of capitals with room for the next word was ended, and so was the line before a label.
    #[test]
    fn a_wrapped_line_changing_case_stays_in_its_paragraph() {
        let edge = LEFT + 220.0;
        let cell = |second: f32| {
            let regions = [
                region(
                    RegionKind::Text,
                    0,
                    vec![
                        fitted("BRIDGEWATER ASH GLEN LANTERN", LEFT, edge - 15.0, 200.0),
                        fitted("MEADOW HOLLOW WILLOW HARBOR", LEFT, second, 216.0),
                        fitted("LANTERN, as Keeper of the", LEFT, LEFT + 150.0, 232.0),
                        fitted("BRIDGEWATER DUNE MAPLE", LEFT, LEFT + 180.0, 248.0),
                        words_at("MEADOW Hall,", LEFT, 264.0, BODY),
                        fitted("Applicant,", edge - 60.0, edge, 280.0),
                        fitted("Respondents.", edge - 80.0, edge, 296.0),
                        words_at("REF ONE", edge + 11.0, 200.0, BODY),
                        words_at("NOTICE", edge + 11.0, 216.0, BODY),
                    ],
                ),
                region(RegionKind::Text, 1, [340.0, 356.0, 372.0].iter().map(|top| words_at(BODY_LINE, LEFT, *top, BODY)).collect()),
            ];
            synthesize(&regions)
        };
        let name = "BRIDGEWATER ASH GLEN LANTERN MEADOW HOLLOW WILLOW HARBOR LANTERN, as Keeper of the BRIDGEWATER DUNE MAPLE MEADOW Hall,";
        let wrapped = cell(edge - 7.0);
        assert!(wrapped.iter().any(|p| p.text == name && p.kind == ParagraphKind::Body), "{wrapped:?}");
        assert!(wrapped.iter().any(|p| p.text == "Applicant,"), "{wrapped:?}");
        let ended = cell(LEFT + 90.0);
        assert!(ended.iter().any(|p| p.text.ends_with("WILLOW HARBOR")), "{ended:?}");
        assert!(ended.iter().any(|p| p.text.starts_with("LANTERN, as Keeper")), "{ended:?}");
    }

    /// A block whose first line runs past the body's edge has no measured room on that line: no wrap
    /// is shown, so the address under a name in capitals is a line of its own.
    #[test]
    fn a_line_past_every_edge_shows_no_wrap() {
        let edge = LEFT + 378.0;
        let left = LEFT + 207.0;
        let mut rows: Vec<Vec<Word>> = [100.0, 116.0, 132.0].iter().map(|top| fitted(BODY_LINE, LEFT, edge, *top)).collect();
        rows.push(fitted("HARBOR WILLOW KEEPERS", left, edge + 10.0, 180.0));
        rows.push(words_at("400 Garden Court", left, 196.0, BODY));
        let texts: Vec<String> = synthesize(&[region(RegionKind::Text, 0, rows)]).into_iter().map(|p| p.text).collect();
        assert!(texts.iter().any(|text| text == "HARBOR WILLOW KEEPERS"), "{texts:?}");
        assert!(texts.iter().any(|text| text == "400 Garden Court"), "{texts:?}");
    }

    /// A page whose body runs past the margin (a negative indent) shares its edge with its own lines,
    /// so a block set to the margin, whose lines wrapped against it, is measured against the edge the
    /// document's other pages share: with it, the block is one paragraph, and without it, it is cut.
    #[test]
    fn a_line_is_measured_against_the_documents_margin_where_its_page_runs_past_it() {
        let word = |text: &str, from: f32, to: f32, top: f32| Word::new(text, [from, top, to, top + BODY], "ocrs");
        let mut rows: Vec<Vec<Word>> = [100.0, 116.0, 132.0].iter().map(|top| fitted(BODY_LINE, LEFT, LEFT + 486.0, *top)).collect();
        rows.push(words_at("of the motion", LEFT, 148.0, BODY));
        let at = LEFT + 216.0;
        rows.push(vec![
            word("Keepers", at, at + 80.0, 200.0),
            word("for", at + 83.0, at + 100.0, 200.0),
            word("Harbor,", at + 103.0, LEFT + 442.0, 200.0),
        ]);
        rows.push(vec![word("and", at, at + 26.7, 216.0), word("Willow", at + 29.7, LEFT + 438.0, 216.0)]);
        let regions = [region(RegionKind::Text, 0, rows)];
        let joined = "Keepers for Harbor, and Willow";
        let has_joined = |paragraphs: Vec<(Paragraph, Rect, Vec<Rect>)>| paragraphs.iter().any(|(p, _, _)| p.text == joined);
        assert!(has_joined(synthesize_with_edges(&regions, &[LEFT + 468.0])));
        assert!(!has_joined(synthesize_with_lines(&regions)));
    }

    /// The lines of a justified block quotation, set in from both margins, all end at one edge: that
    /// edge is the measure they wrap at, and the room after each is none, so the quotation is one
    /// paragraph however far the page's own edge is. A ragged one, whose lines share no edge, has the
    /// page's edge to be measured against: the room after most lines fits the next word, and those
    /// lines each end a paragraph. (A ragged quotation set in from the right is told from an address only by an
    /// edge its lines share.)
    #[test]
    fn a_justified_block_quotation_is_one_paragraph_and_a_ragged_one_is_a_line_each() {
        let right = right_edge(&words_at(BODY_LINE, LEFT, 0.0, BODY));
        let above = || {
            let mut rows: Vec<Vec<Word>> = [100.0, 116.0, 132.0].iter().map(|top| words_at(BODY_LINE, LEFT, *top, BODY)).collect();
            rows.push(words_at("of the motion", LEFT, 148.0, BODY));
            rows
        };
        let text = "of the motion and asks the court to grant the relief sought in it";
        let mut rows = above();
        rows.extend([200.0, 216.0, 232.0, 248.0, 264.0, 280.0].map(|top| fitted(text, LEFT + 72.0, right - 72.0, top)));
        rows.push(words_at("of the motion", LEFT + 72.0, 296.0, BODY));
        assert_eq!(synthesize(&[region(RegionKind::Text, 0, rows)]).len(), 2);
        let mut rows = above();
        let ragged = [
            "of the motion and asks the court to grant",
            "the relief sought in it and for such other",
            "relief as the court finds right and",
            "proper in the premises of the case",
            "before it now",
        ];
        rows.extend(ragged.iter().enumerate().map(|(at, line)| words_at(line, LEFT + 72.0, 200.0 + 16.0 * at as f32, BODY)));
        // Lines that end a word's width or more short of the page's edge are ended; the ones within a
        // word of it wrapped: more paragraphs than the quotation's two.
        assert!(synthesize(&[region(RegionKind::Text, 0, rows)]).len() > 2);
    }

    /// A paragraph's lines share one alignment, so a line goes left of the one before it only as a
    /// return from a first-line indent: a tab stop, or farther to the column's left edge or an edge the
    /// lines after it share. A line set right with a line under it set centred, or with a typed rule
    /// under it that runs back to the margin from far across the column, are separate paragraphs.
    #[test]
    fn a_line_left_of_the_line_before_is_a_return_from_an_indent_or_another_paragraph() {
        let above = || {
            let mut rows: Vec<Vec<Word>> = [100.0, 116.0, 132.0].iter().map(|top| words_at(BODY_LINE, LEFT, *top, BODY)).collect();
            rows.push(words_at("of the motion", LEFT, 148.0, BODY));
            rows
        };
        let right = right_edge(&words_at(BODY_LINE, LEFT, 0.0, BODY));
        let count = |tail: Vec<Vec<Word>>| {
            let mut rows = above();
            rows.extend(tail);
            synthesize(&[region(RegionKind::Text, 0, rows)]).len()
        };
        // A line set right over one set centred, and one set right over a rule typed back to the margin.
        assert_eq!(count(vec![words_at("Applicant,", LEFT + 300.0, 200.0, BODY), words_at("-against-", LEFT + 150.0, 216.0, BODY)]), 3);
        assert_eq!(count(vec![words_at("Respondent.", LEFT + 300.0, 200.0, BODY), fitted("-------------X", LEFT, LEFT + 293.0, 216.0)]), 3);
        // The lines run to the column's right edge, as the lines of a paragraph do: a line set in from both
        // margins and short of the edge, near the column's middle, reads as a centred title.
        // A first-line indent of an inch and of half an inch, returning to the margin, is one paragraph;
        // so is a quotation's, returning to the edge its other lines share.
        let wrapped = |indent: f32, margin: f32| {
            count(vec![
                fitted("of the motion and asks the court to grant it", LEFT + indent, right, 200.0),
                fitted("of the motion and asks the court to grant it", LEFT + margin, right, 216.0),
                fitted("of the motion and asks the court to grant it", LEFT + margin, right, 232.0),
                words_at("of the motion", LEFT + margin, 248.0, BODY),
            ])
        };
        assert_eq!(wrapped(72.0, 0.0), 2);
        assert_eq!(wrapped(36.0, 0.0), 2);
        assert_eq!(wrapped(108.0, 72.0), 2);
    }

    /// A sentence that wrapped so a line opens with the word `Exhibit` and a letter is a line of
    /// its paragraph, not an exhibit label that cuts it before and after; a line that is only the
    /// label still is one.
    #[test]
    fn a_wrapped_line_opening_with_an_exhibit_letter_stays_in_its_paragraph() {
        let wrapped = synthesize(&[region(
            RegionKind::Text,
            0,
            vec![
                words_at(BODY_LINE, LEFT, 200.0, BODY),
                words_at("Exhibit B. The motion submits this memorandum of law in the", LEFT, 218.0, BODY),
                words_at(BODY_LINE, LEFT, 236.0, BODY),
                words_at("of the motion and asks the Court to grant it.", LEFT, 254.0, BODY),
            ],
        )]);
        assert_eq!(wrapped.len(), 1, "{wrapped:?}");
        assert_eq!(wrapped[0].kind, ParagraphKind::Body, "{wrapped:?}");
        for label in ["EXHIBIT A", "Exhibit 3", "Exhibit C \u{2013} Lease"] {
            let paragraphs =
                synthesize(&[region(RegionKind::Text, 0, vec![words_at(BODY_LINE, LEFT, 200.0, BODY), words_at(label, LEFT, 218.0, BODY)])]);
            assert_eq!(paragraphs.len(), 2, "{label}: {paragraphs:?}");
            assert_eq!(paragraphs[1].kind, ParagraphKind::Exhibit, "{label}: {paragraphs:?}");
        }
    }

    /// `words` with the first `count` of them set in bold.
    fn bold(words: Vec<Word>, count: usize) -> Vec<Word> {
        words.into_iter().enumerate().map(|(at, word)| word.with_bold(at < count)).collect()
    }

    /// A paragraph does not change from a line wholly in bold to one with no bold in it: a bold line
    /// that runs to the margin over a body line at a small indent, a line pitch below, is two
    /// paragraphs, where the same lines in one weight are one. A bold phrase that runs into regular
    /// words on its line is a lead-in, and a heading of two bold lines is one heading.
    #[test]
    fn a_paragraph_does_not_change_from_wholly_bold_to_regular() {
        let lines = |rows: Vec<Vec<Word>>| synthesize(&[region(RegionKind::Text, 0, rows)]);
        // The heading stands a little in from the body's first line, which stands in from the margin
        // its last line returns to, so no geometry of these lines ends a paragraph.
        let heading = |top: f32| words_at(BODY_LINE, LEFT + 10.0, top, BODY);
        let body = |top: f32| words_at(BODY_LINE, LEFT + 20.0, top, BODY);
        let last = |top: f32| words_at("of the motion.", LEFT, top, BODY);
        assert_eq!(lines(vec![heading(200.0), body(228.0), last(256.0)]).len(), 1, "no weight: the geometry joins them");
        let paragraphs = lines(vec![bold(heading(200.0), usize::MAX), body(228.0), last(256.0)]);
        assert_eq!(paragraphs.len(), 2, "{paragraphs:?}");
        // A bold lead-in on the line is no bold line.
        assert_eq!(lines(vec![bold(heading(200.0), 3), body(228.0), last(256.0)]).len(), 1);
        // A rule typed after a bold heading takes no weight of its own.
        let mut ruled = bold(words_at("Heading of the point", LEFT + 10.0, 200.0, BODY), usize::MAX);
        ruled.push(Word::new("________", [LEFT + 310.0, 200.0, right_edge(&heading(0.0)), 212.0], "text"));
        assert_eq!(lines(vec![ruled, body(228.0), last(256.0)]).len(), 2);
        // A heading of two bold lines is one paragraph, the body under it another.
        let two = lines(vec![bold(heading(200.0), usize::MAX), bold(heading(228.0), usize::MAX), body(256.0), last(284.0)]);
        assert_eq!(two.len(), 2, "{two:?}");
    }

    /// Two lines on one baseline, a gutter apart (a party line and a title in a caption's two
    /// columns), are not one paragraph, though their boxes touch.
    #[test]
    fn two_lines_on_one_baseline_are_two_paragraphs() {
        let paragraphs = synthesize(&[region(
            RegionKind::Text,
            0,
            vec![words_at("PARTY NAME GROUP LLC,", LEFT, 200.0, BODY), words_at("NOTICE OF FILING BY", 400.0, 200.0, BODY)],
        )]);
        assert_eq!(paragraphs.len(), 2, "{paragraphs:?}");
    }

    /// A hanging item (a marker at the margin, its text and wrapped lines at a tab stop) ends where a
    /// line comes back to the marker's edge, with no punctuation to say so; a first line indented
    /// right of the lines under it is one paragraph with them.
    #[test]
    fn a_line_back_at_the_marker_edge_ends_a_hanging_item() {
        // A quarter-inch hang (18 points) at 13.3 points a line, as a word processor sets it.
        let height = 13.3;
        let hanging = synthesize(&[region(
            RegionKind::Text,
            0,
            vec![
                words_at("a. first item whose text runs on across the line", LEFT, 200.0, height),
                words_at("and wraps to the tab stop at the right of it", LEFT + 18.0, 218.0, height),
                words_at("b. second item whose text runs on across the line", LEFT, 236.0, height),
                words_at("and wraps to the tab stop at the right of it", LEFT + 18.0, 254.0, height),
            ],
        )]);
        assert_eq!(hanging.len(), 2, "{hanging:?}");
        let indented = synthesize(&[region(
            RegionKind::Text,
            0,
            vec![words_at(BODY_LINE, LEFT + 30.0, 200.0, BODY), words_at(BODY_LINE, LEFT, 218.0, BODY), words_at(BODY_LINE, LEFT, 236.0, BODY)],
        )]);
        assert_eq!(indented.len(), 1, "{indented:?}");
    }

    /// A recognised line's box can be twice as tall as its text (a tall mark in it), which puts its top
    /// close under the line above; it is still the next line, one line spacing down by its middle.
    #[test]
    fn a_tall_line_box_under_the_line_above_is_still_the_next_line() {
        let paragraphs = synthesize(&[region(
            RegionKind::Text,
            0,
            vec![words_at(BODY_LINE, LEFT, 200.0, BODY), words_at(BODY_LINE, LEFT, 208.0, 26.0), words_at(BODY_LINE, LEFT, 232.0, BODY)],
        )]);
        assert_eq!(paragraphs.len(), 1, "{paragraphs:?}");
    }

    /// A heading that wraps leaves its last word alone on a line: the word is part of the heading,
    /// not a paragraph of its own.
    #[test]
    fn a_headings_last_word_on_its_own_line_is_part_of_it() {
        let paragraphs = synthesize(&[region(
            RegionKind::Text,
            0,
            vec![words_at("SCHEDULE OF ITEMS FOR", LEFT, 200.0, BODY), words_at("REVIEW", LEFT, 218.0, BODY)],
        )]);
        assert_eq!(paragraphs.len(), 1, "{paragraphs:?}");
        assert!(matches!(paragraphs[0].kind, ParagraphKind::SectionHeading { .. }), "{paragraphs:?}");
        assert_eq!(paragraphs[0].text, "SCHEDULE OF ITEMS FOR REVIEW");
    }

    /// A numbered item's wrapped lines are one item, not one item plus body text.
    #[test]
    fn a_numbered_item_keeps_its_wrapped_lines() {
        let region = region(
            RegionKind::ListItem,
            0,
            vec![
                words_at("1. The defendant failed to appear and", LEFT, 200.0, BODY),
                words_at("therefore the complaint stands.", LEFT, 218.0, BODY),
            ],
        );
        let paragraphs = synthesize(&[region]);
        assert_eq!(paragraphs.len(), 1, "{paragraphs:?}");
        assert_eq!(paragraphs[0].kind, ParagraphKind::Numbered(Decimal));
        assert_eq!(paragraphs[0].text, "The defendant failed to appear and therefore the complaint stands.");
        assert_eq!(paragraphs[0].number, Some(1));
    }

    /// The point headings are one lettered list (A, B …), not one list per heading.
    #[test]
    fn point_headings_are_siblings_of_one_lettered_list() {
        let regions = vec![
            region(RegionKind::Text, 0, vec![words_at("POINT I", LEFT, 200.0, BODY)]),
            region(RegionKind::Text, 1, vec![words_at("THE FIRST ASSIGNMENT OF ERROR", LEFT, 220.0, BODY)]),
            region(RegionKind::Text, 2, vec![words_at("POINT II", LEFT, 260.0, BODY)]),
            region(RegionKind::Text, 3, vec![words_at("THE SECOND ASSIGNMENT OF ERROR", LEFT, 280.0, BODY)]),
        ];
        let paragraphs = synthesize(&regions);
        assert_eq!(paragraphs.iter().filter(|p| p.kind == ParagraphKind::PointLabel).count(), 2, "{paragraphs:?}");
        let letters: Vec<char> = paragraphs
            .iter()
            .filter_map(|p| match p.kind {
                ParagraphKind::PointHeading { letter } => Some(letter),
                _ => None,
            })
            .collect();
        assert_eq!(letters, vec!['A', 'B'], "{paragraphs:?}");
    }

    /// A region's block kind is carried to each of its lines, whatever the text reads as.
    #[test]
    fn blocks_keep_their_region_kind() {
        let paragraphs = synthesize(&legal_regions());
        for kind in [ParagraphKind::Caption, ParagraphKind::Exhibit] {
            assert!(paragraphs.iter().any(|p| p.kind == kind), "{kind:?} missing: {paragraphs:?}");
        }
    }

    #[test]
    fn geometry_is_carried_from_the_lines() {
        let region = region(
            RegionKind::Text,
            0,
            vec![words_at(BODY_LINE, LEFT + 30.0, 200.0, BODY), words_at("of the motion and asks the Court to grant it.", LEFT, 218.0, BODY)],
        );
        let paragraphs = synthesize(&[region]);
        assert_eq!(paragraphs.len(), 1, "{paragraphs:?}");
        let paragraph = &paragraphs[0];
        assert!((paragraph.indent_left - 0.0).abs() < 0.01, "{paragraph:?}");
        assert!((paragraph.indent_first - 30.0).abs() < 0.01, "{paragraph:?}");
        assert!((paragraph.line_spacing - 1.5).abs() < 0.01, "{paragraph:?}");
    }

    /// A mark read in the margin and set into the line it stands beside carries that line's left edge
    /// out of the column; one line out there is no edge of it, whichever way the mark stands off, and
    /// the paragraphs keep the column's own edge.
    #[test]
    fn a_line_alone_out_in_the_margin_is_not_the_columns_edge() {
        for out in [20.0, 40.0, 70.0] {
            let region = region(
                RegionKind::Text,
                0,
                vec![
                    words_at("of the motion", LEFT - out, 200.0, BODY),
                    words_at(BODY_LINE, LEFT, 218.0, BODY),
                    words_at("of the motion and asks the Court to grant it.", LEFT, 236.0, BODY),
                    words_at(BODY_LINE, LEFT, 254.0, BODY),
                    words_at("of the motion and asks the Court to grant it.", LEFT, 272.0, BODY),
                    words_at(BODY_LINE, LEFT, 290.0, BODY),
                    words_at("of the motion and asks the Court to grant it.", LEFT, 308.0, BODY),
                ],
            );
            let paragraphs = synthesize(&[region]);
            assert!(paragraphs.len() >= 2, "out {out}: {paragraphs:?}");
            assert!(paragraphs.iter().all(|p| p.indent_left.abs() < 0.01), "out {out}: {paragraphs:?}");
        }
    }

    /// Headings are levelled by their size: the tallest is level 2, each smaller size one deeper.
    #[test]
    fn heading_levels_follow_the_heading_sizes() {
        let body = words_at(BODY_LINE, LEFT, 200.0, BODY);
        let right = right_edge(&body);
        let regions = vec![
            region(RegionKind::Text, 0, vec![body]),
            region(RegionKind::Text, 1, vec![centred("MEMORANDUM OF LAW IN SUPPORT", 240.0, 24.0, right)]),
            region(RegionKind::Text, 2, vec![centred("THE COMPLAINT FAILS TO STATE A CLAIM", 300.0, 18.0, right)]),
        ];
        let paragraphs = synthesize(&regions);
        let levels: Vec<u8> = paragraphs
            .iter()
            .filter_map(|p| match p.kind {
                ParagraphKind::SectionHeading { level } => Some(level),
                _ => None,
            })
            .collect();
        assert_eq!(levels, vec![2, 3], "{paragraphs:?}");
    }

    /// A page's own line spacing says what a paragraph is: on a double-spaced page the lines of
    /// one paragraph are further apart than a fixed gap allows, and a paragraph ends where its
    /// last line is short; on a single-spaced page a blank line sets a paragraph apart.
    #[test]
    fn paragraphs_follow_the_pages_own_line_spacing() {
        for pitch in [18.0, 24.0, 30.0, 36.0] {
            let at = |n: f32| 200.0 + pitch * n;
            // The indented lines run to the edge, as a paragraph's do, and the line between them to the
            // same edge from the margin.
            let edge = right_edge(&words_at(BODY_LINE, LEFT + 36.0, 0.0, BODY));
            let double = region(
                RegionKind::Text,
                0,
                vec![
                    words_at(BODY_LINE, LEFT + 36.0, at(0.0), BODY),
                    fitted(BODY_LINE, LEFT, edge, at(1.0)),
                    words_at("of the motion", LEFT, at(2.0), BODY),
                    words_at(BODY_LINE, LEFT + 36.0, at(3.0), BODY),
                    words_at("and asks the Court to grant it.", LEFT, at(4.0), BODY),
                ],
            );
            let paragraphs = synthesize(&[double]);
            assert_eq!(paragraphs.len(), 2, "pitch {pitch}: {paragraphs:?}");
            assert!((paragraphs[0].indent_first - 36.0).abs() < 0.01 && paragraphs[0].indent_left.abs() < 0.01, "pitch {pitch}: {paragraphs:?}");
            assert!((paragraphs[0].line_spacing - pitch / BODY).abs() < 0.01, "pitch {pitch}: {paragraphs:?}");
        }
        // Single spaced, a blank line between full-width paragraphs.
        let single = region(
            RegionKind::Text,
            0,
            vec![
                words_at(BODY_LINE, LEFT, 200.0, BODY),
                words_at(BODY_LINE, LEFT, 218.0, BODY),
                words_at(BODY_LINE, LEFT, 254.0, BODY),
                words_at("and asks the Court to grant it.", LEFT, 272.0, BODY),
            ],
        );
        assert_eq!(synthesize(&[single]).len(), 2);
    }

    /// A first line indented from the full line before it opens a paragraph, though no short line
    /// ended the one above; the same indent on a wrapped line of a list item does not.
    #[test]
    fn an_indented_line_after_a_full_line_opens_a_paragraph() {
        for indent in [24.0, 36.0, 54.0] {
            let region = region(
                RegionKind::Text,
                0,
                vec![
                    words_at(BODY_LINE, LEFT + indent, 200.0, BODY),
                    words_at(BODY_LINE, LEFT, 218.0, BODY),
                    words_at(BODY_LINE, LEFT + indent, 236.0, BODY),
                    words_at(BODY_LINE, LEFT, 254.0, BODY),
                ],
            );
            let paragraphs = synthesize(&[region]);
            assert_eq!(paragraphs.len(), 2, "indent {indent}: {paragraphs:?}");
            assert!((paragraphs[1].indent_first - indent).abs() < 0.01, "indent {indent}: {paragraphs:?}");
        }
    }

    /// An item whose first line stands left of its wrapped lines (a typed marker outdented from
    /// its text) hangs: its left edge is where the wrapped lines start, and its first line is
    /// outdented from there.
    #[test]
    fn a_marker_outdented_from_the_wrapped_lines_is_a_hanging_indent() {
        for hang in [18.0, 30.0, 44.0] {
            let region = region(
                RegionKind::Text,
                0,
                vec![
                    words_at(BODY_LINE, LEFT, 200.0, BODY),
                    words_at("(b) Plaintiff submits this memorandum of law in support of the", LEFT, 240.0, BODY),
                    words_at("of the motion", LEFT + hang, 258.0, BODY),
                ],
            );
            let paragraphs = synthesize(&[region]);
            assert_eq!(paragraphs.len(), 2, "hang {hang}: {paragraphs:?}");
            let item = &paragraphs[1];
            assert!((item.indent_left - hang).abs() < 0.01, "hang {hang}: {item:?}");
            assert!((item.indent_first + hang).abs() < 0.01, "hang {hang}: {item:?}");
        }
    }

    /// A short centred line of body size, in capitals or not, is a heading and is centred; the
    /// wrapped last line of a paragraph, set from the margin, is not.
    #[test]
    fn a_centred_title_in_body_size_is_a_centred_heading() {
        for title in ["Statement of Facts", "THE FIRST ISSUE", "Argument"] {
            let body = words_at(BODY_LINE, LEFT, 200.0, BODY);
            let right = right_edge(&body);
            let region = region(
                RegionKind::Text,
                0,
                vec![
                    body,
                    words_at("Plaintiff submits this memorandum of law in", LEFT, 218.0, BODY),
                    centred(title, 254.0, BODY, right),
                    words_at(BODY_LINE, LEFT, 290.0, BODY),
                ],
            );
            let paragraphs = synthesize(&[region]);
            let headings: Vec<&Paragraph> = paragraphs.iter().filter(|p| matches!(p.kind, ParagraphKind::SectionHeading { .. })).collect();
            assert_eq!(headings.len(), 1, "{title}: {paragraphs:?}");
            assert!(headings[0].centred && headings[0].bold && headings[0].text == title, "{title}: {paragraphs:?}");
            assert!(paragraphs.iter().filter(|p| p.kind == ParagraphKind::Body).all(|p| !p.centred), "{title}: {paragraphs:?}");
        }
    }

    /// `text` as one line spread from `left` to `right`, as a justified or filled line is.
    fn fitted(text: &str, left: f32, right: f32, top: f32) -> Vec<Word> {
        let mut words = words_at(text, left, top, BODY);
        let scale = (right - left) / (right_edge(&words) - left);
        for word in &mut words {
            word.rect[0] = left + (word.rect[0] - left) * scale;
            word.rect[2] = left + (word.rect[2] - left) * scale;
        }
        words
    }

    /// A block of lines set in from the margins is one paragraph of the body's, not a run of centred
    /// titles whose last line, ending as a sentence does, breaks away: the lines share a left edge,
    /// and a title set in the middle has edges of its own, so a heading of two lines of different
    /// lengths is still a centred heading.
    #[test]
    fn a_block_set_in_from_the_margins_is_not_a_run_of_centred_titles() {
        let body = words_at(BODY_LINE, LEFT, 200.0, BODY);
        let right = right_edge(&body);
        // (inset from the left margin, inset from the right, the block's short last line)
        for (inset_left, inset_right, last) in [(72.0, 72.0, "of the motion."), (112.0, 50.0, "of the motion; and")] {
            let block = |top: f32, text: &str| fitted(text, LEFT + inset_left, right - inset_right, top);
            let region = region(
                RegionKind::Text,
                0,
                vec![
                    body.clone(),
                    words_at(BODY_LINE, LEFT, 218.0, BODY),
                    block(236.0, "The Court has long held that the onus of proof"),
                    block(254.0, "rests with the party that seeks the relief and that"),
                    block(272.0, "a bare assertion in a petition does not meet it"),
                    words_at(last, LEFT + inset_left, 290.0, BODY),
                    words_at(BODY_LINE, LEFT, 326.0, BODY),
                ],
            );
            let paragraphs = synthesize(&[region]);
            assert_eq!(paragraphs.len(), 3, "inset {inset_left}: {paragraphs:?}");
            assert!(paragraphs.iter().all(|p| p.kind == ParagraphKind::Body && !p.centred), "inset {inset_left}: {paragraphs:?}");
            assert!(paragraphs[1].text.ends_with(last), "inset {inset_left}: {paragraphs:?}");
        }
        // Two lines of one title, of different lengths, have different left edges: still one centred heading.
        let region = region(
            RegionKind::Text,
            0,
            vec![
                body.clone(),
                words_at(BODY_LINE, LEFT, 218.0, BODY),
                centred("The Complaint Fails to State a Claim", 254.0, BODY, right),
                centred("Against Defendant", 272.0, BODY, right),
                words_at(BODY_LINE, LEFT, 308.0, BODY),
            ],
        );
        let paragraphs = synthesize(&[region]);
        let headings: Vec<&Paragraph> = paragraphs.iter().filter(|p| matches!(p.kind, ParagraphKind::SectionHeading { .. })).collect();
        assert_eq!(headings.len(), 1, "{paragraphs:?}");
        assert!(headings[0].centred && headings[0].text == "The Complaint Fails to State a Claim Against Defendant", "{paragraphs:?}");
    }

    /// Headings of one size are levelled by their dress: centred ones above those at the margin.
    #[test]
    fn centred_headings_stand_above_those_at_the_margin() {
        let body = words_at(BODY_LINE, LEFT, 200.0, BODY);
        let right = right_edge(&body);
        let text = vec![body, words_at(BODY_LINE, LEFT, 218.0, BODY), words_at(BODY_LINE, LEFT, 236.0, BODY)];
        let regions = vec![
            region(RegionKind::Text, 0, text),
            region(RegionKind::Text, 1, vec![centred("THE FIRST ISSUE", 290.0, BODY, right)]),
            region(RegionKind::Text, 2, vec![words_at("THE SECOND ISSUE", LEFT, 330.0, BODY)]),
        ];
        let levels: Vec<u8> = synthesize(&regions)
            .iter()
            .filter_map(|p| match p.kind {
                ParagraphKind::SectionHeading { level } => Some(level),
                _ => None,
            })
            .collect();
        assert_eq!(levels, vec![2, 3]);
    }
}
