//! The order a page's text lines are read in.
//!
//! ocrs finds a page's lines and hands them back in an order of its own: it takes the topmost
//! line as the start of a paragraph, then goes down the page taking every line that lies
//! horizontally over the line it took last, and leaves the rest for the next paragraph. A line
//! that is shorter than the next line's indent (the last line of a paragraph, a word or two long,
//! above the indented first line of the next) shares no width with it, so the next line is left
//! behind, and the lines under it, which do lie over the short one, are taken instead: the stranded
//! line is read after the last line of the page. On the five scanned court papers measured, the
//! words out of place were that, and the same thing in two-column blocks.
//!
//! The order is decided here instead, from the lines' boxes alone: down the page, left to right
//! along a row, except that where lines stand side by side across a gutter (the parties of a
//! caption and its title, a signature block beside a date) the left column is read to its end
//! before the right one, as a table's cells are. A mark beside a line of text and after it (a
//! speck on the scan, the margin tick, a second detection of one of the line's words) is not part
//! of the text; it comes after the page's text.

use rten_imageproc::RotatedRect;

/// A line's box, where in the input it came, and the row it stands on.
#[derive(Clone, Copy, Debug)]
struct Item {
    index: usize,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    row: usize,
}

impl Item {
    fn height(&self) -> f32 {
        self.bottom - self.top
    }

    fn width(&self) -> f32 {
        self.right - self.left
    }

    fn middle(&self) -> f32 {
        (self.top + self.bottom) / 2.0
    }

    fn centre(&self) -> f32 {
        (self.left + self.right) / 2.0
    }

    /// Too short to be a column or a line of text: a few letters, a speck.
    fn narrow(&self) -> bool {
        self.width() < NARROW * self.height()
    }

    /// Whether `self` and `other` are on one row: their middles differ by less than [`SAME_ROW`]
    /// of the shorter one's height.
    fn on_row_with(&self, other: &Item) -> bool {
        (self.middle() - other.middle()).abs() < SAME_ROW * self.height().min(other.height())
    }
}

/// Two lines are on one row when their middles differ by less than this many of the shorter
/// one's heights.
const SAME_ROW: f32 = 0.6;

/// The space between two lines on a row is a gutter when it is wider than this many line heights.
const GUTTER: f32 = 0.5;

/// A line crosses a gutter when it reaches this many line heights past it on both sides; a line
/// that only leans into the gutter (a right-aligned `Plaintiffs,`) stays in its column.
const OVERHANG: f32 = 0.5;

/// A line narrower than this many of its heights is a mark, not a column of text.
const NARROW: f32 = 3.0;

/// Two neighbouring words of a found line are on different lines when the space between them is
/// wider than this many line heights: a word space is a quarter of one and a justified one no more
/// than a half, so a space this wide is a gutter or a tab.
const LINE_BREAK: f32 = 1.5;

/// `line` cut wherever two neighbouring words stand more than [`LINE_BREAK`] line heights apart,
/// so that what the line finder joined across a gutter is read as the two lines it is. The finder
/// joins words on a row by their overlap alone; a stray mark in the gutter between a caption's
/// parties and its title (the bracket or colon that divides them, read as a letter) is enough to
/// carry a row's left half and right half into one line, and a column read to its end cannot then
/// be told from the row. The words and their order are kept.
fn split_at_wide_gaps(line: Vec<RotatedRect>) -> Vec<Vec<RotatedRect>> {
    let bounds: Vec<Option<[f32; 4]>> =
        line.iter().map(|word| rten_imageproc::bounding_rect(std::iter::once(word)).map(|b| [b.left(), b.top(), b.right(), b.bottom()])).collect();
    let mut heights: Vec<f32> = bounds.iter().flatten().map(|b| b[3] - b[1]).filter(|height| height.is_finite() && *height > 0.0).collect();
    heights.sort_by(f32::total_cmp);
    let Some(&height) = heights.get(heights.len() / 2) else { return vec![line] };
    let mut out: Vec<Vec<RotatedRect>> = Vec::new();
    let mut right: Option<f32> = None;
    for (word, bound) in line.into_iter().zip(bounds) {
        let apart = matches!((right, bound), (Some(right), Some(bound)) if bound[0] - right > LINE_BREAK * height);
        if apart || out.is_empty() {
            out.push(Vec::new());
        }
        if let Some(last) = out.last_mut() {
            last.push(word);
        }
        right = bound.map(|bound| bound[2]).or(right);
    }
    out
}

/// `lines` (each a line's word boxes) in reading order. A found line that runs across a gutter is
/// first cut in two ([`split_at_wide_gaps`]).
pub(crate) fn sorted(lines: Vec<Vec<RotatedRect>>) -> Vec<Vec<RotatedRect>> {
    let lines: Vec<Vec<RotatedRect>> = lines.into_iter().flat_map(split_at_wide_gaps).collect();
    let boxes: Vec<[f32; 4]> = lines
        .iter()
        .map(|line| rten_imageproc::bounding_rect(line.iter()).map_or([f32::NAN; 4], |b| [b.left(), b.top(), b.right(), b.bottom()]))
        .collect();
    let mut lines: Vec<Option<Vec<RotatedRect>>> = lines.into_iter().map(Some).collect();
    order(&boxes).into_iter().filter_map(|i| lines.get_mut(i).and_then(Option::take)).collect()
}

/// The indices of `boxes` (`[left, top, right, bottom]`, y down) in reading order, each once. A
/// box that is not a box (not finite, or without width or height) comes last.
pub(crate) fn order(boxes: &[[f32; 4]]) -> Vec<usize> {
    let mut items = Vec::with_capacity(boxes.len());
    let mut unusable = Vec::new();
    for (index, &[left, top, right, bottom]) in boxes.iter().enumerate() {
        if [left, top, right, bottom].iter().all(|v| v.is_finite()) && right > left && bottom > top {
            items.push(Item { index, left, top, right, bottom, row: 0 });
        } else {
            unusable.push(index);
        }
    }
    items.sort_by(|a, b| a.middle().total_cmp(&b.middle()).then(a.left.total_cmp(&b.left)));
    let (text, marks) = rows(&items);
    let mut out = read(&text);
    out.extend(marks.iter().map(|item| item.index));
    out.extend(unusable);
    out
}

/// `items`, sorted down the page, as rows (each row's lines left to right, numbered) and, apart,
/// the marks that stand beside text and after it.
fn rows(items: &[Item]) -> (Vec<Item>, Vec<Item>) {
    let (mut text, mut marks) = (Vec::with_capacity(items.len()), Vec::new());
    let mut rest = items;
    let mut row = 0;
    while let Some(first) = rest.first() {
        let len = rest.iter().take_while(|item| first.on_row_with(item)).count().max(1);
        let (this, after) = rest.split_at(len);
        let mut this = this.to_vec();
        this.sort_by(|a, b| a.left.total_cmp(&b.left));
        let mut has_text = false;
        for item in this {
            if item.narrow() && has_text {
                marks.push(item);
            } else {
                has_text |= !item.narrow();
                text.push(Item { row, ..item });
            }
        }
        rest = after;
        row += 1;
    }
    (text, marks)
}

/// `items`, in rows down the page, in reading order: a run of lines that stand in columns is read
/// column by column, everything else as it comes.
fn read(items: &[Item]) -> Vec<usize> {
    let mut out = Vec::with_capacity(items.len());
    // `items[..done]` is in `out`.
    let (mut done, mut at) = (0, 0);
    while at < items.len() {
        let Some((cut, row_end)) = gutter(items, at) else {
            at += 1;
            continue;
        };
        // The columns run up and down from this row for as long as the lines keep clear of the
        // gutter: the first line across it ends them.
        let slack = OVERHANG * items.get(at).map_or(0.0, Item::height);
        let clear = |item: &Item| !(item.left < cut - slack && item.right > cut + slack);
        let mut start = at;
        while start > done && items.get(start - 1).is_some_and(clear) {
            start -= 1;
        }
        let mut end = row_end;
        while items.get(end).is_some_and(clear) {
            end += 1;
        }
        out.extend(items.get(done..start).unwrap_or_default().iter().map(|item| item.index));
        let (left, right): (Vec<Item>, Vec<Item>) = items.get(start..end).unwrap_or_default().iter().copied().partition(|item| item.centre() < cut);
        out.extend(read(&left));
        out.extend(read(&right));
        (done, at) = (end, end);
    }
    out.extend(items.get(done..).unwrap_or_default().iter().map(|item| item.index));
    out
}

/// Whether the row that starts at `at` has a gutter in it: two neighbouring lines of text with
/// the width of a gutter between them. The middle of the first gutter, and the index after the
/// row. The left line is wholly left of the middle and the right line wholly right of it.
fn gutter(items: &[Item], at: usize) -> Option<(f32, usize)> {
    let first = items.get(at)?;
    if at.checked_sub(1).and_then(|before| items.get(before)).is_some_and(|before| before.row == first.row) {
        return None;
    }
    let len = items.get(at..)?.iter().take_while(|item| item.row == first.row).count();
    let row = items.get(at..at + len)?;
    let found =
        row.iter().zip(row.iter().skip(1)).find(|(a, b)| !a.narrow() && !b.narrow() && b.left - a.right > GUTTER * a.height().min(b.height()));
    found.map(|(a, b)| ((a.right + b.left) / 2.0, at + len))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line 12 tall at `top`, from `left` to `right`.
    fn line(left: f32, top: f32, right: f32) -> [f32; 4] {
        [left, top, right, top + 12.0]
    }

    /// The same lines in an order that has nothing to do with the page: a fixed shuffle, so the
    /// test says the same thing every run. Returns the shuffled boxes and, for each, where it was.
    fn shuffled(boxes: &[[f32; 4]], seed: u64) -> (Vec<[f32; 4]>, Vec<usize>) {
        let mut at: Vec<usize> = (0..boxes.len()).collect();
        let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        for i in (1..at.len()).rev() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            at.swap(i, (state >> 33) as usize % (i + 1));
        }
        (at.iter().map(|&i| boxes[i]).collect(), at)
    }

    /// Asserts that `page`, listed in the order it should be read, is read in that order whatever
    /// order it is handed over in (twelve different ones).
    fn assert_reads_in_listed_order(page: &[[f32; 4]], what: &str) {
        let expected: Vec<usize> = (0..page.len()).collect();
        for seed in 0..12 {
            let (given, at) = shuffled(page, seed);
            let read: Vec<usize> = order(&given).into_iter().map(|i| at[i]).collect();
            assert_eq!(read, expected, "{what}, seed {seed}");
        }
    }

    /// A page of body text: paragraphs of two to five lines at a double-spaced pitch, the first
    /// line indented, the last as wide as `last` says. `skew` lowers each line by that much per
    /// unit across, as a scan that is not quite straight does.
    fn body(last: &[f32], skew: f32) -> Vec<[f32; 4]> {
        let mut out = Vec::new();
        let mut top = 72.0;
        for (p, width) in last.iter().enumerate() {
            let lines = 2 + p % 4;
            for k in 0..lines {
                let (left, right) = match (k, k + 1 == lines) {
                    (0, false) => (108.0, 540.0),
                    (_, false) => (72.0, 540.0),
                    (0, true) => (108.0, 108.0 + *width),
                    (_, true) => (72.0, 72.0 + *width),
                };
                out.push([left, top + skew * left, right, top + skew * right + 12.0]);
                top += 28.0;
            }
        }
        out
    }

    /// The failure that started this: the last line of a paragraph, narrower than the next line's
    /// indent, strands that next line when lines are taken by the width they share. Whatever the
    /// width of the short line, the page's lines come back in their order down the page, from any
    /// order they are given in and on a scan that is not straight.
    #[test]
    fn a_short_last_line_does_not_strand_the_next_paragraph() {
        for skew in [0.0, 0.004, -0.007] {
            for width in [4.0, 12.0, 30.0, 35.0, 37.0, 60.0, 150.0, 468.0] {
                assert_reads_in_listed_order(&body(&[width; 7], skew), &format!("skew {skew}, last line {width} wide"));
            }
        }
    }

    /// A caption: court lines across the page, then the parties on the left and the title of the
    /// paper on the right, side by side, then the body. The parties are read before the title, as
    /// the cells of the table they are, and the body after both.
    #[test]
    fn a_caption_reads_its_left_column_before_its_right() {
        let parties =
            [(72.0, 113.0, 299.0), (72.0, 128.0, 297.0), (274.0, 156.0, 320.0), (177.0, 170.0, 218.0), (72.0, 196.0, 321.0), (72.0, 210.0, 270.0)];
        let title = [
            (338.0, 113.0, 452.0),
            (338.0, 153.0, 496.0),
            (338.0, 167.0, 496.0),
            (338.0, 181.0, 496.0),
            (337.0, 195.0, 496.0),
            (338.0, 209.0, 497.0),
        ];
        let mut page = vec![line(72.0, 72.0, 340.0), line(72.0, 86.0, 190.0)];
        page.extend(parties.iter().map(|&(l, t, r)| line(l, t, r)));
        page.push(line(72.0, 279.0, 128.0));
        page.extend(title.iter().map(|&(l, t, r)| line(l, t, r)));
        page.extend([line(112.0, 314.0, 539.0), line(73.0, 342.0, 540.0), line(73.0, 370.0, 540.0)]);
        assert_reads_in_listed_order(&page, "caption");
    }

    /// Signature blocks and the like: a date at the left and the signer's block at the right.
    /// Beside each other they are read left then right; one under the other, top down.
    #[test]
    fn a_signature_block_is_read_by_column() {
        let beside = [
            line(72.0, 400.0, 540.0),
            line(72.0, 462.0, 180.0),
            line(108.0, 476.0, 195.0),
            line(324.0, 462.0, 523.0),
            line(324.0, 476.0, 400.0),
            line(324.0, 490.0, 480.0),
        ];
        assert_reads_in_listed_order(&beside, "side by side");
        let stacked = [line(324.0, 100.0, 523.0), line(324.0, 114.0, 400.0), line(72.0, 142.0, 180.0), line(108.0, 156.0, 195.0)];
        assert_reads_in_listed_order(&stacked, "one under the other");
    }

    /// Three columns are read column by column, and a line across the gutters ends them: what
    /// follows it is a new run of columns.
    #[test]
    fn columns_run_until_a_line_crosses_them() {
        let mut page = Vec::new();
        for column in 0..3 {
            for row in 0..3 {
                page.push(line(72.0 + 160.0 * column as f32, 100.0 + 14.0 * row as f32, 72.0 + 160.0 * column as f32 + 120.0));
            }
        }
        page.push(line(72.0, 170.0, 540.0));
        for column in 0..2 {
            for row in 0..2 {
                page.push(line(72.0 + 240.0 * column as f32, 200.0 + 14.0 * row as f32, 72.0 + 240.0 * column as f32 + 200.0));
            }
        }
        assert_reads_in_listed_order(&page, "columns");
    }

    /// A line that leans into the gutter by less than it takes to cross it stays in its column,
    /// and one that reaches across does not.
    #[test]
    fn leaning_into_the_gutter_is_not_crossing_it() {
        let leaning = [line(72.0, 100.0, 299.0), line(274.0, 128.0, 320.0), line(338.0, 100.0, 452.0), line(338.0, 128.0, 496.0)];
        assert_reads_in_listed_order(&leaning, "leaning");
        let across = [line(72.0, 100.0, 299.0), line(338.0, 100.0, 452.0), line(72.0, 128.0, 400.0), line(338.0, 142.0, 496.0)];
        assert_reads_in_listed_order(&across, "across");
    }

    /// A speck on the scan beside a line, the margin tick, a second detection of a word of the
    /// line: each is a mark beside text and after it, so it is read after the page's text, not in
    /// the middle of a paragraph, and it does not make the page two columns. A number before the
    /// text of its row is not one.
    #[test]
    fn marks_beside_text_come_after_the_text() {
        let page =
            [line(108.0, 100.0, 540.0), line(72.0, 128.0, 540.0), line(72.0, 156.0, 300.0), line(562.0, 99.0, 566.0), line(300.0, 129.0, 333.0)];
        assert_reads_in_listed_order(&page, "marks");
        let numbered = [line(72.0, 100.0, 90.0), line(108.0, 101.0, 540.0), line(72.0, 128.0, 540.0)];
        assert_reads_in_listed_order(&numbered, "numbered");
    }

    /// Every box comes back exactly once, whatever the boxes are: none lost, none doubled, no
    /// loop, and boxes that are not boxes at the end.
    #[test]
    fn every_line_is_returned_once_whatever_the_boxes() {
        let mut state = 7u64;
        let mut next = move |range: f32| {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((state >> 40) as f32 / (1u64 << 24) as f32) * range
        };
        for round in 0..200 {
            let n = round % 40;
            let mut boxes: Vec<[f32; 4]> = (0..n)
                .map(|_| {
                    // Widths from nothing to the page, heights from a sliver to a headline; some
                    // overlap, some touch, some are the same box.
                    let (left, top) = (next(500.0), next(700.0));
                    [left, top, left + next(500.0), top + next(40.0)]
                })
                .collect();
            if let Some(first) = boxes.first().copied() {
                boxes.push(first);
            }
            boxes.push([f32::NAN, 0.0, 10.0, 10.0]);
            boxes.push([10.0, 10.0, 10.0, 20.0]);
            boxes.push([f32::INFINITY, 0.0, f32::INFINITY, 5.0]);
            let mut got = order(&boxes);
            assert_eq!(&got[got.len() - 3..], &[boxes.len() - 3, boxes.len() - 2, boxes.len() - 1], "round {round}: the unusable boxes come last");
            got.sort_unstable();
            assert_eq!(got, (0..boxes.len()).collect::<Vec<_>>(), "round {round}");
        }
    }

    #[test]
    fn no_lines_have_no_order() {
        assert!(order(&[]).is_empty());
        assert!(sorted(Vec::new()).is_empty());
    }

    /// A word box 12 tall at `top`, from `left` to `right`.
    fn word(left: f32, top: f32, right: f32) -> RotatedRect {
        RotatedRect::from_rect(rten_imageproc::RectF::from_tlbr(top, left, top + 12.0, right))
    }

    /// The (left, top) of each line's first word, which says which line it is.
    fn starts(lines: &[Vec<RotatedRect>]) -> Vec<(f32, f32)> {
        lines.iter().filter_map(|line| rten_imageproc::bounding_rect(line.iter())).map(|b| (b.left(), b.top())).collect()
    }

    /// Word spaces up to a line and a half are one line's, however loose the line is set; a wider
    /// space is a gutter and cuts the line, whatever else stands in it. No word is lost or moved.
    #[test]
    fn a_wide_space_inside_a_found_line_makes_two_lines() {
        let line = |gaps: &[f32]| {
            let mut at = 10.0;
            gaps.iter()
                .map(|gap| {
                    let w = word(at, 100.0, at + 40.0);
                    at += 40.0 + gap;
                    w
                })
                .collect::<Vec<_>>()
        };
        for gaps in [&[3.0, 3.0, 3.0][..], &[4.0, 12.0, 17.0][..], &[17.9, 0.0, 6.0][..]] {
            assert_eq!(split_at_wide_gaps(line(gaps)).len(), 1, "gaps {gaps:?}");
        }
        for (gaps, cuts) in [(&[4.0, 30.0, 4.0][..], 2), (&[4.0, 30.0, 40.0, 4.0][..], 3), (&[18.5, 4.0, 4.0][..], 2)] {
            let cut = split_at_wide_gaps(line(gaps));
            assert_eq!(cut.len(), cuts, "gaps {gaps:?}");
            let lefts: Vec<f32> = cut.iter().flatten().map(|w| bounding(w).0).collect();
            let want: Vec<f32> = line(gaps).iter().map(|w| bounding(w).0).collect();
            assert_eq!(lefts, want, "gaps {gaps:?}: every word kept, in its place");
        }
        assert_eq!(split_at_wide_gaps(Vec::new()).len(), 1, "a line of no words is handed back as it came");
    }

    fn bounding(w: &RotatedRect) -> (f32, f32) {
        rten_imageproc::bounding_rect(std::iter::once(w)).map_or((f32::NAN, f32::NAN), |b| (b.left(), b.right()))
    }

    /// A caption row whose gutter holds a stray mark comes back from the line finder as one line
    /// across the page, which a column read cannot take apart. Cut at the gutter, the row is two
    /// lines and the left column is read to its end before the right one, as when no mark stands in
    /// the gutter. The mark goes with the title it stands beside.
    #[test]
    fn a_row_bridged_by_a_mark_in_the_gutter_is_read_by_column() {
        for mark_gap in [24.0, 30.0, 60.0] {
            let bridged = vec![
                word(72.0, 100.0, 140.0),
                word(146.0, 100.0, 200.0),
                word(200.0 + mark_gap, 100.0, 208.0 + mark_gap),
                word(216.0 + mark_gap, 100.0, 300.0 + mark_gap),
            ];
            let page = vec![bridged, vec![word(72.0, 114.0, 190.0)], vec![word(216.0 + mark_gap, 114.0, 300.0 + mark_gap)]];
            let read = starts(&sorted(page));
            assert_eq!(
                read,
                vec![(72.0, 100.0), (72.0, 114.0), (200.0 + mark_gap, 100.0), (216.0 + mark_gap, 114.0)],
                "mark {mark_gap} from the left half"
            );
        }
    }
}
