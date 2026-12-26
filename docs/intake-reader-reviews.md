# Intake reader: reuse and root-cause reviews

Records for the two fixes to how a scanned court paper is read (line order, and the space between
words). No client text is quoted anywhere in this repository; the pages used to reproduce both
defects were generated with invented words.

## Line order: `crates/ocr/src/reading_order.rs`

Native-Code-First Review:
- Need: an order for a page's recognised lines that survives a short last line before an indented first line, and reads a caption's columns one after the other.
- Search: crates/ocr/src/page_layout.rs (analyze_page, cluster_lines, same_block), crates/ocr/src/ocrs.rs:190 (the find_text_lines call), crates/ocr/Cargo.toml (ocrs 0.13.1, rten-imageproc 0.26), ocrs src/lib.rs and src/layout_analysis.rs upstream (layout_analysis is a private module, find_text_lines its only public entry), crates/ocr/src/ocrs.rs pad_line (already calls rten_imageproc::bounding_rect).
- Native option: ocrs find_text_lines is kept for grouping words into lines; rten_imageproc::bounding_rect is reused for the line boxes; analyze_page was considered for the order.
- Gap: analyze_page orders blocks by top and left and cuts a block at 0.75 line heights, so double-spaced lines each stand alone and caption rows interleave (the reason eb98f3efe moved reading order off it); ocrs has no ordering that survives a short line before an indented one.
- Decision: write new, narrow: one pure function over the line boxes, wired in at the one place the lines are produced, because the ordering is private to a dependency and the in-repo one has the wrong shape.
- Duplication check: not a second path over analyze_page, which types and groups regions after the fact; this orders the lines the recogniser returns, once, before recognition, and nothing else in crates/ocr orders lines.

Root-Cause Review:
- Symptom: 414 of 8,542 body words (4.8 %) out of place on five scanned court papers, already out of place in the ocr_words list, so the loss is in recognition order and not in the export.
- Root cause: the underlying order rule in ocrs layout_analysis::find_text_lines (called from crates/ocr/src/ocrs.rs, Ocr::recognize) chains a paragraph by horizontal overlap with the previous line only and never reconsiders a line it skipped, so the line after a line narrower than its indent is read after the last line of the page, with the lines under it taken first.
- Evidence: a synthetic page (invented words, double-spaced, indented paragraphs, short last lines) read by the installed reader moves 10 or 11 words in four of six pages, always the line after the short one; the deferral rule is the one in the ocrs source; a literal Python port of the new order puts the five real papers at 33 words moved against 398 (fewest moves that would put the page right).
- Scope: the class of pages with a last line narrower than the next line's indent, and any two-column block (caption, signature); not rotated text, not Tesseract (its own order).
- Fix strategy: repair the source of the order, taking it out of ocrs's chain at the one place it is chosen: down the page and left to right along a row, columns read to their end, a mark beside text read after it.
- Regression test: the unit tests in crates/ocr/src/reading_order.rs cover any last-line width, three skews, twelve listing orders, a caption, a signature block, three columns, lines leaning into the gutter, marks and numbers, and a permutation property over random and degenerate boxes.
- Blast radius: the order of words in every OCR layer the reader writes; pages in real multi-column layouts rely on the column rule; the CI run and the five-paper rerun are the check.

## Paragraph spacing, hanging indents, centred headings: `crates/ocr/src/synthesis.rs`

Native-Code-First Review:
- Need: a scanned paper's paragraphs, left and hanging indents and headings measured the way the page sets them, not by a fixed line gap.
- Search: crates/ocr/src/synthesis.rs (close, geometry, role_of, assign_levels, Frame::of), crates/export/src/as_word.rs (block_props, paragraph), Cargo.toml and crates/export/Cargo.toml (craft-wordmodel, the pinned dependency at craft-libs rev 0a6e42b80, whose ParaProps.align and Align::Center were read upstream), crates/ocr/src/page_layout.rs (the region kinds and CAPTION_TOP).
- Native option: the existing synthesis rules are kept and corrected in place (close, geometry, role_of, assign_levels); craft-wordmodel's own Align::Center carries the centring; no new component.
- Gap: close compares a line gap to a fixed 1.2 line heights, so on a double-spaced page every line is its own paragraph; geometry takes the minimum left edge, so a hanging indent is never measured; a heading needs capitals and enlargement, and no alignment reaches Word.
- Decision: extend the existing functions (wrap the page's own pitch into Frame, add one field each to Paragraph and Metrics), because each defect is a wrong rule in code that exists.
- Duplication check: nothing else groups lines, measures indents or marks headings; the caption table is one small function beside the existing table detector, taking only blocks it does not.

Root-Cause Review:
- Symptom: 354 paragraphs for a 93-paragraph memo, 28 to 30 percent of left indents right against 76 to 82 on text PDFs, hanging list items exported as indented paragraphs, headings written at the margin, and no caption table.
- Root cause: the underlying rules in synthesis.rs assume single-spaced text: close (a fixed 1.2 line heights) splits every double-spaced line into a paragraph of one line, so a paragraph's indent is that of one line; geometry takes the smallest left edge of the lines so the first line outdented from its wrapped lines is lost; Word gets no alignment at all; the caption's right column is not marked and the table detector needs three aligned rows.
- Evidence: leftdiff output on the memo shows the six lettered items whose left indent went from 1.96 to 1.52 once their markers were read in order; a count of left-indent misses over the five papers shows the dominant one is a first-line-indented paragraph exported at left 0.5 with no first-line indent; paragraph counts 354, 268, 113, 81, 55 against 93, 111, 43, 25, 30 in the originals; headdiag shows the headings found as Heading 2 and bold but written left where the original centres them.
- Scope: the class of double-spaced pages and of pages whose list items hang, which court papers are; single-spaced pages keep the old gap rule as well; centring only for headings and point labels.
- Fix strategy: repair the source rules: the page's own line pitch decides what is close, the wrapped lines decide the left edge, centred position decides alignment and a heading's level from its dress, and a two-column caption becomes the table it is.
- Regression test: unit tests in synthesis.rs (pitches 18 to 36, hanging 18 to 44, titles in capitals or not, levels by dress), page_layout.rs (gutters 250 to 380, no-table cases) and the export tests (one-row caption table in place, centred heading in Word).
- Blast radius: every scanned paper's paragraph grouping and indents; the five-paper and two-2011-scan reruns on the hosted build are the check.

## The page's vertical axis: `crates/engine/src/compare.rs`

Root-Cause Review:
- Symptom: after the synthesis fixes the memo still exported 354 paragraphs for 93, no caption table, and a double-spaced page's lines each a paragraph, with the left-indent rate unchanged.
- Root cause: the underlying fault is the vertical axis at the hand-off, crates/engine/src/compare.rs (synthesized_page): the words it gives page_layout and synthesis come from visible_rect, which is y up, while those read a page from its top left, y down; every line stood above the line before it, so no line was close to the one before it by any rule, old or new, and the caption's columns ran the wrong way.
- Evidence: a hand-built layer of eight double-spaced rows of alternating sizes (one block per row) exported as eight paragraphs with the new build and the old; the new build's headings were centred, so synthesis ran; reading visible_rect in compare.rs shows height minus y.
- Scope: the class of every scanned page, whatever its spacing; single-spaced pages with blank lines were affected too, as header and footer margins and the caption's top-of-page test were measured from the bottom.
- Fix strategy: fix the source at the hand-off: turn the rects over where they enter page layout and turn the paragraphs' rects back where they leave, so each side keeps its own convention; the export's caption table reads its blocks y up.
- Regression test: the engine test a_double_spaced_ocr_layer_is_paragraphs_not_lines (pitches 18, 28, 40) and the export caption-table test, now in y-up rects.
- Blast radius: every OCR page's regions (headers, footers, captions, signatures are now found where the page puts them), paragraph grouping and indents; the five-paper and two-2011-scan reruns are the check.

## A mark is not a caption's title column: `crates/ocr/src/page_layout.rs`

Root-Cause Review:
- Symptom: a page of body paragraphs is written as a one-row table with one huge cell (about 230 words) and a one-letter cell (page 5 of the complaint); the numbered paragraphs inside it are merged into one.
- Root cause: two faults meet, and the second is the one fixed. (1) The page has lines typed `Caption`: `is_caption` types a region of two lines or more in the top 40 percent of the page `Caption` when any line of it ends in a party word (`plaintiff`, `defendant`), and the page layout's lines are fragments of rows (blocks of one OCR phrase each, split where word heights jitter), so a fragment of body prose such as "31. Plaintiff" qualifies on a continuation page. `analyze_page` is given no previous page by `synthesized_page`, so every page is judged as a first one. (2) `caption_columns` then takes the first line standing higher than the one before it as the right column's start, and everything above it as the left column; a speck at the margin (read as a letter, 8 points wide) is such a line, so its "caption" is the page's text and the mark.
- Evidence: the page exported alone at build cd5b3d9 has the table. Deleting its one margin mark removes it; deleting every party word on the page (plaintiff, defendant, in any form) removes it, deleting one of them does not (several lines qualify); deleting every line above 400 points from the page bottom removes it while deleting those above 500 does not, so the typed lines are in the page's first 40 percent. The table has one row, which the generic table detector (`tables`) cannot produce from fewer than two rows; a first attempt that counted rows differently there left the table in place at build 48055fc, and is reverted.
- Scope: any page after a caption-typed line with a mark higher than the line before it; real captions' right columns hold text.
- Fix strategy: the right column must hold text, not only marks: at least one of its lines is as wide as three of its heights (`MARK_WIDTH`, the measure `reading_order` takes for a mark), so a caption whose title column is one line (an index number) stays a table. Fault (1), typing prose as a caption on a page that is not a first page, is not fixed here: the page's position in the paper is not known to the layout, and the party-word rule is what tells a real caption's lines.
- Regression test: page_layout.rs, `a_mark_is_not_the_right_half_of_a_caption_but_one_title_line_is`.
- Blast radius: a caption whose right column is only marks is no table; the five-paper rerun is the check.

## Cutting found lines at a wide space (tried, reverted)

A cut of the line finder's lines at spaces wider than 1.5 line heights (reading_order.rs, commit dc6d7dddf) was built and measured at 48055fc and removed: it changed which lines the recogniser reads (words out of place 31 to 56 on the five papers, lost sentence-final periods) and ended the column read of the caption it was written for early (the gutter of the first row sat at a different place from the rows under it), so the title's rows were read after the parties'. The cause it addressed (the line finder joining a row's two halves across a stray mark in the gutter, 27 points against word spaces of 4) stands unfixed.

## A caption is a block in the top of the page: `crates/ocr/src/page_layout.rs` (is_caption)

Root-Cause Review:
- Symptom: lines of a page of body paragraphs are typed `Caption` (page 5 of the complaint at build 48055fc, and at cd5b3d9), which makes each of them a paragraph of its own and let a margin mark pass for the right half of a caption.
- Root cause: the underlying fault is `is_caption`: it types a region `Caption` when the region's first line is in the top 40 percent of the page and any of its lines ends in a party word, and a region is a chain of lines (each within a line's gap of the one above), so on a page of paragraphs a region runs from the top 40 percent down to the bottom of the page. One line ending in "Plaintiff" or "Defendant" anywhere in the chain types all of it.
- Evidence (the page alone, edited in its text layer and exported by the shipped build): with the lines' heights all made equal the stray caption table is still there, so jitter in word heights, and the row fragments it could cause, is not needed; dropping the party words of the top 40 percent (four of them) leaves it; dropping those down to 253 points above the page bottom (about 540 points from the top) removes it. A region that starts in the band and is typed by words 540 points down is the region running down the page. `previous` is not the origin: `is_caption` does not read it, it only decides whether a margin region is a header or footer, and no word of the five papers lies in either margin band (0 of 9,000), so passing the previous page would change nothing here.
- Scope: any page whose body paragraphs chain from the top of the page (a continuation page, a page of numbered paragraphs) and have a line ending in a party word. A real caption is a block of its own, and may sit on a later page.
- Fix strategy: the block must lie in the band, not only start in it (`rect.bottom <= CAPTION_TOP * height`), as the constant's own doc says ("a party/caption block sits in").
- Regression test: page_layout.rs, `a_block_that_runs_down_the_page_is_not_a_caption_for_a_party_word`.
- Blast radius: a caption merged into the body's chain (the lines under it a line's gap apart) loses its type; the three captions of the bench are the check.

## The column's edge is where two lines stand: `crates/ocr/src/synthesis.rs` (Frame::of)

Native-Code-First Review:
- Need: a left and a right edge of the text column that one stray line cannot move.
- Search: crates/ocr/src/synthesis.rs (Frame::of, geometry, median), crates/ocr/src/reading_order.rs (NARROW, the existing notion of a mark), the words-rich output of the five scans (confidence and suspect flags), crates/ocr/src/confidence.rs.
- Native option: `median` and the existing frame; the recogniser reports no confidence or suspect flag for these words (every confidence is null and no word is flagged), so there is nothing to filter on at recognition.
- Gap: the edge was the minimum and maximum of the lines' edges, which any one line moves.
- Decision: extend `Frame::of` with one small function (`column_edge`) that takes the outermost edge two lines share.
- Duplication check: nothing else computes the column's edges; `MARK_WIDTH`, which the earlier commit added to page_layout.rs, is removed in favour of reading_order's `NARROW`.

Root-Cause Review:
- Symptom: the notice's left-indent score fell from 42 to 32 at build 7d6a470 (and was only 42 before): ordinary paragraphs of that paper are written 39 to 42 points to the right of where the original has them.
- Root cause: the underlying fault is `Frame::of`: the frame's left edge is the smallest left edge of any body line, and every paragraph's `indent_left` is its left minus the frame's (`geometry`). A speck at the left margin (x = 32; the column starts at 74) was read as a letter and set into the line it stands on ("C February 28 ..."), so that line starts at 32, the frame's left is 32, and every paragraph on the page is indented 42 points more than it is.
- Evidence: the speck is in the recogniser's word list at x = 32, y = 340, 5 points wide; the original has no left indent on those paragraphs and the reading has 39 to 42 (`Memorandum of Law...` 39); 74 - 32 = 42; the two court lines, which were headings (centred, indent not written) and became caption blocks (indent written) at 7d6a470, went from 0.0 to 0.58 inch, which is what moved the score. The same measure carried the notice's 42 at cd5b3d9.
- Scope: the recogniser's word list holds 7 words (complaint), 34 (memo, two-letter marks at the right margin), 2 (notice) and none (the first and third papers of the bench) outside the text column's sides; they carry no confidence, and a mark cannot be told from a printed small thing (a paragraph number at the margin, a bracket in a caption's gutter, a page number) by anything the recogniser reports, so no word is dropped. They are kept in the words and kept out of the column's measurement.
- Fix strategy: an edge of the column is one two lines stand at (within half a line's height): the outermost shared edge, for both sides; with no two lines sharing one, the outermost, as before.
- Regression test: synthesis.rs, `a_line_alone_out_in_the_margin_is_not_the_columns_edge` (offsets 20, 40, 70).
- Blast radius: the frame's left and right edges of every page, hence every paragraph's indent, the short-line and centring tests; pages whose lines all stand at different edges keep the outermost.

## A caption's lines are paragraphs in its cells: `crates/export/src/as_word.rs`

Root-Cause Review:
- Symptom: the first paper's caption cells are one paragraph each (the original has five and two), so the reading's kept paragraph starts fall into the cell and count as merges; every other caption is written a paragraph per line.
- Root cause: the underlying fault is the table model: `Cell` holds one string, the caption's lines are joined into it with line endings (layout.rs, `caption_table`), and the Word writer writes a cell as one paragraph whose line endings are line breaks (`as_word::table`), the meaning that rule has for any other cell (#4723). The model has no way to say "each line is a paragraph".
- Evidence: reading the writer and the model; the reading's cell word counts equal the originals' to within a few words (35+32 against 35+30).
- Scope: the caption table of every scanned paper; other cells are unchanged.
- Fix strategy: `Cell.paragraphs` says each line is a paragraph; the caption's cells set it and the Word writer writes one paragraph per line.
- Regression test: tests.rs, `a_caption_in_two_columns_is_a_one_row_table_in_its_place` (three paragraphs and two).
- Blast radius: the Word output of caption tables; HTML, RTF and slides keep the text as before.

## A row's words are one line wherever they start: `crates/ocr/src/page_layout.rs` (cluster_lines)

Root-Cause Review:
- Symptom: after the block fix, a body page's first line still types a region `Caption` (page 5 of the complaint at build 2856f2c): its text ends in a party word although the sentence goes on.
- Root cause: the underlying fault is `cluster_lines`: words come in sorted by top, which jitters by one to three points along a row, and each joins the first line it fits; a row's first two words in that order can be further apart than a gutter (4 line heights), so they start two lines, a word between them joins only the first, and the two lines are never joined. The row is cut into fragments ("31. Plaintiff" and the rest), and a fragment ending in a party word is a caption line to `is_caption`.
- Evidence: on the page alone at build 2856f2c, deleting the one word "Plaintiff" of that row removes the table; making every word the same height removes it too (the tops then do not jitter); a replay of the layout's line forming over the page's text lines gives the same three fragments ("31. Plaintiff", the middle of the row, its last word) for that row.
- Scope: every row of every page; the fragments feed block forming, caption typing, and signature and list typing.
- Fix strategy: a word that fits two lines joins them: the lines are one row.
- Regression test: page_layout.rs, `a_row_whose_first_words_start_far_apart_is_one_line`.
- Blast radius: every region's lines are whole rows more often, so regions and their types change on all papers (fewer fragments typed `Caption`, `Signature` or list items); the bench is the check.

## A signature block starts at its marker: `crates/ocr/src/page_layout.rs` (classify)

Root-Cause Review:
- Symptom: at build a14d5e0 the last page of the complaint, a verification, is written one paragraph per line, its title is no heading, and the bench's heading scores fell (80 to 60 and 50 to 0).
- Root cause: the underlying fault is `classify`, which types a whole block `Signature` when any of its lines holds `Dated:`, `Sworn to` or `By:`, and a block is a chain of lines a line apart. Once rows were whole lines (the row fix before it) the verification's paragraphs and its jurat chained into one block of 16 or 17 lines, so all of them became signature lines, and block kinds write each line as a paragraph.
- Evidence: the page alone, exported by builds 2856f2c and a14d5e0: the first has body paragraphs and a heading, the second one paragraph per wrapped line; a replay of the block forming over the page's lines gives one block of 17 lines with a signature marker in it at gaps of 0.75 and of 0.5 line heights, so the gap rule is not what joins them.
- Scope: every block holding a marker line that does not start with it.
- Fix strategy: a signature begins at its marker: the block is cut there, the lines above it are classified as the body.
- Regression test: page_layout.rs, `the_lines_above_a_signature_marker_are_not_the_signature`.
- Blast radius: blocks with a marker line below their start; signature blocks that start with the marker are as before.

## A picture's own recognised words are not the page's text: `crates/engine/src/compare.rs` (export_pages_within)

Native-Code-First Review:
- Need: stop the invisible words a recognition pass leaves over a letterhead or a signature picture from being exported as page text beside that picture.
- Search: crates/engine/src/compare.rs (the `ocr` rule and its stamp filter, `scan_present`, `placed`), crates/engine/src/ocr.rs (`covered`, `ALREADY_ON_PAGE`, the "already on the page" test for recognised words), crates/engine/src/tests.rs (`a_page_whose_visible_text_dominates_keeps_its_invisible_block`, the scan-with-stamp test), crates/edit/src/text/blocks.rs (`TextBlock::invisible`), crates/edit/src/images.rs (`reading_images`).
- Native option: the page's own invisible/visible split (`TextBlock::invisible`), the page-sized-scan test already in the function, and `covered` with its 0.5 convention, which already decides when one box is another's reading.
- Gap: the function drops the visible blocks of an OCR page and keeps everything on any other page, so the invisible words of a picture that is not the page's scan are exported twice (as the picture and as text over it) and take part in the page layout tests.
- Decision: extend at the one place the blocks are chosen: a non-OCR page whose visible text is more than twice the invisible text drops an invisible block lying (half or more) on a picture that is not page-sized. `covered` and `ALREADY_ON_PAGE` are made `pub(crate)` for it; no new constant.
- Duplication check: the OCR-page branch is untouched; the rule is the other side of its 2-to-1 boundary and uses the same coverage test the recogniser uses for words it has read already.

Root-Cause Review:
- Symptom: a letter made in Word and then put through Acrobat's text recognition reads into Word as floating text boxes on every page that carries the letterhead picture (the whole file, for a letter with the picture on each page).
- Root cause: `export_pages_within` hands the writer every block of a page that is not OCR, invisible ones included, and `Block` does not say which they are. The recognition pass reads every picture of the page, so the letterhead's words arrive as invisible blocks lying inside the picture's own box; `as_word::positioned` then sees text overlapping a picture and positions the whole page. The same blocks, exported as text, would also print the picture's words a second time over it.
- Evidence: real files, text-show operators by rendering mode: the pages that turn into text boxes hold a few mode-3 shows, all inside the picture's box, and the picture's box holds no visible text; removing only those mode-3 shows from the page content and exporting again leaves no text box on any of those pages (before: every page). A plain Word-made PDF with the same letterhead and no recognition pass has no such blocks and flows. Nothing in the page's text is rotated or oversized on those pages.
- Scope: any page whose visible text carries it and whose pictures were read by a recognition pass: letterheads, logos, signature pictures, stamps. Invisible text away from every picture, and every OCR page, is as before.
- Fix strategy: on such a page an invisible block that lies on a picture (not the page-sized scan) is that picture's reading: leave it out of the page's blocks.
- Regression test: engine tests.rs, `an_invisible_block_on_a_picture_of_a_visible_page_is_that_pictures_reading` (the page-level blocks and the Word output, with invisible text on and off the picture).
- Blast radius: pages with a recognition layer over a part-page picture and more than twice as much visible text; the words are in the picture, which is kept. A scan inset from the page edge by more than the page-sized tolerance has an invisible layer that is not the smaller side, so it is not touched.

## An invisible block's size is the recogniser's guess: `crates/engine/src/compare.rs` (export_pages_within)

Root-Cause Review:
- Symptom: a page with no picture on it at all reads into Word as text boxes only (a page of a Word-made PDF that was put through text recognition).
- Root cause: `export_pages_within` writes each block's `size` from `TextBlock::size`, which for invisible text is the words' median box height (`TextBlock::phrase_size`), a measure of the recogniser's box, not a type size. One stray invisible mark recognised from a speck is a box many times the body size; `as_word::positioned` takes a block at twice the body size or more for a watermark and boxes the page when it overlaps any other block. The OCR path never has this: `synthesized_page` sets every paragraph in the page's body size.
- Evidence: the page's content has one text show in rendering mode 3 at a font size many times the body's, and nothing else unusual; its other pages, which have none, flow.
- Scope: invisible blocks on a page whose visible text carries it; they keep their text, their place and the choice to export them.
- Fix strategy: such a block takes the median size of the page's visible blocks.
- Regression test: engine tests.rs, `an_invisible_block_on_a_visible_page_takes_the_pages_body_size` (the block's size, and no text box in the Word output).
- Blast radius: the type size of invisible text on non-OCR pages, which a heading guess and the watermark test read; a page with no visible text keeps the block's own size.

## A picture over the text is what floats: `crates/export/src/as_word.rs` (positioned, floating_pictures)

Native-Code-First Review:
- Need: keep a page's text as flowing paragraphs when a picture (a signature over its block) overlaps the text's boxes.
- Search: crates/export/src/as_word.rs (`positioned`, `positioned_page`, `covers_page`, `overlaps`, `word_doc`), crates/export/src/layout.rs (`items_filtered`'s image filter, which the OCR-scan exemption already uses), crates/export/src/tests.rs (the tests naming `positioned` behaviour), crates/automation/tests/it/automation.rs (the invoice test).
- Native option: `positioned_page` already writes pictures as floating objects behind the text at their own place; `items_filtered` already leaves chosen images out of flow; `covers_page` already says what is the page's own art.
- Gap: `positioned` returns one answer for the whole page, so one picture overlapping one line boxes the page.
- Decision: extend: the picture-writing loop of `positioned_page` becomes `float_picture`, used by both; `positioned` keeps rotated text, oversized text over other text, and page-sized art over text; any other picture lying over a block is floated and left out of flow.
- Duplication check: one picture placement for both paths; no second overlap test (`overlaps` is the same function).

Root-Cause Review:
- Symptom: the last page of a signed letter or court paper (the page with the signature picture) reads into Word as text boxes only, and the page's text cannot be edited as paragraphs.
- Root cause: `as_word::positioned` decides for the whole page, from one pair of boxes: any picture that overlaps any text block by more than a hairline makes every block of the page a text box. The pair it is looking at is an object on the page (a picture of its own place and size) and some text; the cost of the overlap is carried by the picture, not by the paragraphs.
- Evidence: object lists of the real files' pages: every page that became text boxes has a picture of a small part of the page that overlaps the boxes of a few text lines, and every page without one flows; the rendering shows the picture drawn over the typed signature lines. No such page has rotated or oversized text, and the page-sized scans and art are exempt or positioned as before.
- Scope: any flowing page with a part-page picture over its text. Page-sized art with text over it, rotated text and oversized text over text keep the whole page positioned.
- Fix strategy: such a picture floats behind the text at its own place (one anchor paragraph at the top of the page) and is left out of flow; the text flows.
- Regression test: export tests.rs, `word_keeps_a_page_with_a_clear_image_and_big_title_in_flow` (the picture moved over the body text: no text box, a floating picture, the text in order), and the existing tests that keep page-sized art, a watermark and rotated text positioned.
- Blast radius: Word output of pages with a part-page picture over text. The old test line that expected text boxes for it now expects the floating picture; the other positioned-page tests are unchanged. Floating text positions come from the page's own boxes, so the picture lands where it was on the page, and the text flows from the producer's own geometry, which Word may break differently.

## Finding, no change: a page that carries two recognition layers

Not a fix; recorded so the count is not mistaken for a loss.
- Symptom: for files recognised by two programs one after the other, the words of the page's text layer are about twice the words the Word file holds.
- Source: such a page holds the first program's text drawn in white fill under the page picture, the second program's text in rendering mode 3 over it, and any stamps added afterwards as black visible text. Both layers read the one picture, so the layer counts add to about two copies of the page. The export keeps the mode-3 layer (the OCR rule in `export_pages_within`) and the white layer is dropped as the second copy.
- Evidence: the Word file holds all but about one to two percent of the mode-3 layer's words (the difference is encoding and quote marks); the white layer's strings run words together, so its word count is not comparable; an independent recognition of the page images finds a word count within a few percent of the Word file's and far below the layer total.
- What is dropped for real: visible vector text drawn after the recognition (the clerk's filing stamps) is on an OCR page and is not in the mode-3 layer, so it is not exported. `a_scanned_page_with_a_small_visible_stamp_is_ocr_and_exports_its_ocr_text` asserts that choice; its comment's reason (the stamp is in the OCR layer too) is true only for a stamp that was part of the scan. Whether such stamps should be in an exemplar is a decision for the owner, not a defect of the reader.

## A text PDF's blocks carry the structure of the paragraphs they belong to: `crates/engine/src/compare.rs` (export_pages_within)

Native-Code-First Review:
- Need: a PDF printed from Word keeps what the reader already finds in a scan: heading levels, the two-column caption as a table, numbered items, centring and line spacing, while its own text, sizes, weights, colours and spacing stay exact.
- Search: crates/engine/src/compare.rs (`synthesized_page`, `export_pages_within`), crates/ocr/src/page_layout.rs (`analyze_page`, `caption_columns`), crates/ocr/src/synthesis.rs (`synthesize_with_rects`, `Builder::push`), crates/export/src/layout.rs (`caption_table`, `items_filtered`, `paragraphs`), crates/export/src/as_word.rs (`paragraph`, `block_props`), crates/export/src/flow.rs (`join_wrapped`), crates/edit/src/text_regions/grouping.rs (`group_layout`, `row_rect`), crates/export/Cargo.toml and crates/engine/Cargo.toml (no new dependency).
- Native option: the OCR path's own classification (`analyze_page`, line forming, `caption_columns`, `synthesize_*`) is reused as it is, now behind one function (`read_pieces`) that `synthesized_page` and the text-page path both call; the writer's `caption_table`, `ParagraphKind` handling and `Metrics` are used unchanged.
- Gap: (1) `synthesize_with_rects` does not say which lines went into which paragraph, and a text PDF's input is not one word per line; (2) `TextBlock` did not carry its rows' boxes, and a reading block is a style run that can hold several rows or several paragraphs, so the synthesizer cannot be fed blocks; (3) `caption_table` made one cell line per block, which is a line per run on a text page.
- Decision: extend, narrowly: `synthesize_with_lines` (the same function, plus each paragraph's line boxes; `synthesize_with_rects` now calls it), one field `TextBlock::row_rects` set where rows are pushed, the OCR function factored into `read_pieces` with its output unchanged, `native_blocks` giving each native block (cut at paragraph boundaries where it holds more than one) the kind, order and metrics of its paragraph, and `caption_lines` joining the runs of a line.
- Duplication check: no second classifier, no second synthesizer and no second caption detector; the text path calls the same `read_pieces` the OCR path does, and the writer is not given a text-page branch (an OCR page's order handling is not touched).

Root-Cause Review:
- Symptom: a Word-made PDF exports with every paragraph as plain body text: headings matched 80, 0, 33, 6 and 0 percent against the Word originals of five papers, and no caption table was rebuilt.
- Reproduction: engine tests.rs `a_text_pdfs_blocks_carry_the_structure_of_the_paragraphs_they_belong_to` (a text PDF with a two-column caption at three gutters, a heading and body text; before the change every block is `Body`).
- Source: crates/engine/src/compare.rs, `export_pages_within`, the visible-page branch: every block was built with `kind: ParagraphKind::Body`, `order: 0` and `Metrics::default()` (the comment there named text-PDF synthesis as a later step), so the structure step that only OCR pages went through (`synthesized_page`) never ran for a page with real text.
- Root cause: the same as the source, stated as the reason the value was wrong: the visible-page branch never asked the classification for what each block is, so the writers received a constant. The writers already turn `CaptionColumn` into a table, `SectionHeading` into heading styles, `Numbered` into a list and `Metrics` into indents, centring and spacing for any page (`as_word::paragraph`, `layout::caption_table`); they were given nothing to act on. The values were wrong where they were made, not where they are read.
- Evidence: the code at the source line and its comment; the writers' use of `kind`, `order` and `metrics` read in as_word.rs and layout.rs; the engine test above.
- Scope: any Word-made (or other word processor) PDF whose text has a court caption, headings in capitals, numbered items or measured indents, at any gutter, spacing or font; not tied to one paper's words. Not covered: a heading that is neither all capitals nor larger (the rule is the synthesizer's; a bold sentence-case line still gets the font-size heading guess), pages left positioned by design (rotated text, page-sized art), and a caption whose two columns the PDF writes row by row (the columns are found from the order the text is drawn in, as on a scan).
- Fix: the text page's rows (not its blocks, which are style runs and may hold several rows or paragraphs) are read by the OCR path's own classification; each native block keeps its text, size, weight, colour and spacing and takes the kind, order and geometry of its paragraph, a list item's or point heading's kind only on its first line. A block that holds rows of two paragraphs is cut where one ends. The caption's cell lines join a line's runs.
- Fix strategy: repair the source at the one place the blocks are built, reusing the OCR classification unchanged (OCR pages go through the same function with the same input and are unchanged); a page past 4,000 rows keeps its blocks as body text, as the reading is quadratic.
- Generalization: every page the classification can read, not the five papers; the test runs three caption gutters and a page with no structure.
- Regression test: the engine test in tests.rs `a_text_pdfs_blocks_carry_the_structure_of_the_paragraphs_they_belong_to`, the export test `a_text_pages_caption_runs_make_one_paragraph_per_row`; the existing OCR tests are the check that OCR output is unchanged.
- Blast radius: Word, HTML, RTF output of text PDFs: headings and lists become real styles and lists, running header and footer lines become a section's header and footer, the caption becomes a table. Not measured here: no Rust build on this Mac; the five-paper rerun on the hosted build is the check.

## A picture over text is placed from that text: `crates/export/src/as_word.rs` (float_picture)

Native-Code-First Review:
- Need: a signature picture over typed lines keeps its place against those lines when Word flows the text at its own metrics.
- Search: crates/export/src/as_word.rs (`float_picture`, `floating_pictures`, `word_doc`, `positioned_page`, `overlaps`), crates/export/src/layout.rs (`Item::Para`, `items_filtered`), craft-wordmodel `para/float.rs` at craft-libs rev 0a6e42b80 (`Float::v_rel`, `Anchor::Paragraph`, read upstream).
- Native option: the model's own `Anchor::Paragraph` and an object pushed into the paragraph that holds the text; `float_picture`, `overlaps` and the item stream are reused.
- Gap: `float_picture` always anchors to the page, from a paragraph of no height at the top of the page.
- Decision: extend `float_picture` with the paragraph's top; `host_block` picks the block the picture covers most and `hosted_top` finds the body paragraph that holds it; a picture with none keeps the page anchor.
- Duplication check: one placement function; the page anchor remains for the cases it was written for (positioned pages, OCR pages, pictures over a table, header or footer).

Root-Cause Review:
- Symptom: in a LibreOffice render of the Word copy the signature picture lands about one line off its signature block.
- Reproduction: export tests.rs `a_picture_over_text_keeps_its_place_against_the_paragraph_it_lies_over` (the pair shifted down the page keeps one offset; before, the offset from the page changed with the shift).
- Source: crates/export/src/as_word.rs, `float_picture` (and its caller in `word_doc`): `v_rel: Anchor::Page` with the picture's page position, in an anchor paragraph before the page's text.
- Root cause: the picture's position was recorded against the page, but what it belongs to is the text it lies over, and that text flows in Word's own line heights and spacing and moves; the distance between picture and text is the difference between the producer's layout and Word's, which grows down the page.
- Evidence: the anchor and offsets in `float_picture`; the test above, which fails on the page anchor and holds on the paragraph anchor.
- Scope: any picture over flowing body text, whatever the text's metrics. A picture over a table cell, a running header or footer, or on an OCR page keeps its page anchor, as does a picture on a positioned page.
- Fix: the picture is an object of the paragraph it lies over, placed from that paragraph's top (`Anchor::Paragraph`), so it moves with the text; the horizontal place stays the page's.
- Fix strategy: fix where the position is made: `float_picture` takes the paragraph's top and the caller hands it the paragraph that holds the block the picture covers most.
- Generalization: the offset is independent of where the pair stands on the page (the test shifts it by 100 points).
- Regression test: the export test `a_picture_over_text_keeps_its_place_against_the_paragraph_it_lies_over` and `a_picture_over_recognised_text_keeps_its_place_on_the_page`.
- Blast radius: Word output of flowing pages with a part-page picture over body text; not rendered here (no Rust build on this Mac); the LibreOffice render of the five-paper rerun is the check.

## First measurement on five Word-made papers: four faults the text-page path exposed

Native-Code-First Review:
- Need: the same paragraph structure on a text page without the scan's assumptions: where a caption starts in the order the text is drawn, what makes a heading, where a one-line paragraph's left edge is, and an exact list indent.
- Search: crates/ocr/src/page_layout.rs (`caption_columns`), crates/ocr/src/synthesis.rs (`geometry`, `role_of`, `Role::Label`), crates/engine/src/compare.rs (`native_blocks`), crates/export/src/as_word.rs (`list_props`, `block_props`), crates/export/src/layout.rs (`paragraphs`, `continued_from`), crates/export/src/flow.rs (`join_wrapped`).
- Native option: all four are corrections inside the existing functions (the jump search, the text-page metrics at the one place they are taken from the synthesizer, the list indent); no new component.
- Gap: each rule was written for a scan, which draws top down, shows no weight, and has no tabs or first-line indents to tell apart.
- Decision: extend: `caption_columns`' jump search, `native_blocks`, `list_props`.
- Duplication check: nothing else finds a caption's columns, reads a heading or writes a list indent; the text path still calls the one reading.

Root-Cause Review:
- Symptom: against the five Word originals, paragraph left-indent matching fell on all five (by 4 to 31 points), bold matching fell on two (by 6 to 14 points), and no caption table was rebuilt on two.
- Reproduction: ocr `a_margin_line_drawn_before_the_caption_does_not_hide_its_columns`; engine `a_text_pages_emphasis_and_one_line_offsets_are_read_from_the_page`; export `a_numbered_paragraph_measured_at_the_margin_is_written_at_the_margin`.
- Source: (1) crates/ocr/src/page_layout.rs, `caption_columns` (the `jump` search): the right column was taken to start at the first line that stands higher than the one before it, anywhere; a word processor writes the page number before the body, so the first step up is from the foot of the page to the top and the caption was rejected for having no caption line before it. (2) crates/engine/src/compare.rs, `native_blocks`: a one-line paragraph's offset was written as a left indent because the synthesizer, with no wrapped line, takes the first line's start for the paragraph's left edge, and a centred paragraph kept its offset on top of its alignment. (3) the same function: `Role::Label` types a line of capitals as a heading because a scan shows no weight; a text page shows it, and capitals not set in bold or larger were given the bold Heading style. (4) crates/export/src/as_word.rs, `list_props`: an indent that measured as none was left unset, and an unset indent on a list paragraph is the list level's own hanging indent.
- Root cause: in each the value was derived from evidence the scan has and the text page does not, or the reverse: (1) a drawing order that starts at the top; (2) a wrapped line to place the left edge; (3) no font weight; (4) an unset field read as a measurement.
- Evidence: the content order of the two failing papers (the page-number run first, then the caption's left column, then its right), the formats of the regressed paragraphs (single-line paragraphs with a first-line indent in the original and a left indent in the output, numbered paragraphs at a hanging indent the original does not have, non-bold paragraphs in the Heading style), the bench scorer's per-paragraph formats.
- Scope: (1) any page whose first-drawn lines are not the top of the page; (2) any one-line paragraph on a text page; (3) any all-capitals line not set in bold or larger; (4) any list paragraph whose measured indent is none, on a text or scanned page.
- Fix: (1) the right column starts at the first step up after a caption line; (2) a one-line paragraph's offset is its first-line indent and a centred paragraph has no indent; (3) a heading typed from capitals alone is Body unless the text is bold or larger than the body by the synthesizer's own factor; (4) list paragraphs write their measured indents, zero included.
- Fix strategy: correct each at the place the wrong value is made, on the text-page path (1 and 4 also on the scan path: 1 changes only a page whose first step up has no caption line before it, 4 only a list paragraph measured at none).
- Regression test: the three tests above; existing caption, heading and list tests are the check that scans are otherwise unchanged.
- Blast radius: scanned pages with a numbered paragraph at no indent now write that, not the list's hanging indent; text pages' one-line paragraphs; heading styles on text pages. Not measured here: no Rust build on this Mac; the five-paper and 2011-scan reruns are the check.

## A scan's caption lines are not the runs of one line: `crates/export/src/layout.rs` (caption_lines)

Root-Cause Review:
- Symptom: on a scanned order, six one-line paragraphs of the caption area's column became two, their fragments glued with no space (word count down by four), against the build before the text-page work.
- Reproduction: the export test `scanned_caption_lines_with_overlapping_boxes_stay_separate_lines` (one block per line, boxes that overlap the neighbours' by more than half).
- Source: crates/export/src/layout.rs, `caption_lines`, written for the runs of a text page's line: it joined consecutive caption blocks whose boxes share a line (`on_one_line`, over half the shorter height) with a space only where the source or a gap said so.
- Root cause: the join assumed that boxes that overlap are one line, which is true of a text page's runs and false of a scan: a scan's caption column is one block per recognised line, and the boxes of small recognised fragments are taller than their spacing. The producer's own identity for a line was available and not used: the runs of one line are the blocks it gave one `order`.
- Evidence: the page has no visible text at all (its page content is one picture), so it takes the scan path; the only change on that path is this join; the glued tokens are exactly the fragments of consecutive caption lines.
- Scope: any caption column of a scan whose recognised lines' boxes overlap; text pages are unchanged because their runs of one line share an order.
- Fix: join only blocks of the same `order` that share a line.
- Fix strategy: use the producer's line identity instead of the geometry alone, at the one place the cell's lines are made.
- Regression test: the export test above, and `a_text_pages_caption_runs_make_one_paragraph_per_row` for text pages.
- Blast radius: scan caption cells return to one paragraph per recognised line, as before the text-page work.

## A typed number drawn apart from its text is the first piece of one paragraph: `crates/engine/src/compare.rs` (native_blocks, join_pieces)

Native-Code-First Review:
- Need: a numbered or lettered paragraph of a Word-made PDF, whose number is a text object of its own with a tab before the text, comes out as one paragraph holding the number and the text.
- Search: crates/engine/src/compare.rs (`native_blocks`, `rows_of`, `read_pieces`), crates/export/src/layout.rs (`paragraphs`, `continued_from`, `Item::Para`), crates/export/src/flow.rs (`bullet_items`, `is_bullet`, `on_one_line`), crates/export/src/as_word.rs (`paragraph`, `list_props`, `without_typed_number`), crates/ocr/src/synthesis.rs (`marker_led`, `decimal_marker`, `Role::Numbered`), crates/edit/src/text_regions/grouping.rs (`group_reading_blocks`, `opens_with_marker`), crates/engine/Cargo.toml and crates/export/Cargo.toml (no new dependency).
- Native option: the synthesizer already says which lines are one paragraph (`Reading::placed`), and `native_blocks` already takes each block's kind, order and geometry from it; the writer already strips a typed number from a numbered paragraph's first run (`without_typed_number`) and `marker_led` is the synthesizer's own test for a line led by a marker.
- Gap: `native_blocks` maps blocks to paragraphs one to many (a block holding rows of two paragraphs is cut) and never many to one, so a paragraph whose first line is two text objects is two blocks that both carry the item's kind; `layout::paragraphs` cannot join them (the text block's box starts at its wrapped lines, left of the number's end) and `bullet_items` only pairs bullets.
- Decision: extend `native_blocks` narrowly: a `join_pieces` step that puts the second piece of a paragraph to the first when the first is a bare typed marker and both lie on the paragraph's first line; expose `marker_led` (made `pub`) rather than write a fourth marker test.
- Duplication check: the join sits beside the cut it mirrors, in the one function that gives a text page's blocks their paragraph; the writer is not given a second way to pair a number with text, and the existing bullet pairing in the export crate is not touched.

Root-Cause Review:
- Symptom: against the Word originals, one paper had 21 numbered paragraphs for 11 numbers (10 of them empty) and another 67 for 58 (9 empty); the numbering in the Word file ran ahead of the original's, and a lettered list came out as a paragraph per letter followed by paragraphs of text.
- Reproduction: engine tests.rs `a_typed_number_and_its_text_are_one_block_of_the_paragraph` (three numbered paragraphs, number at one tab stop and text at another, double spaced); before the change each item is two numbered blocks, the first only its number.
- Source: crates/engine/src/compare.rs, `native_blocks`, where each block takes `kind` from the paragraph it belongs to when it holds the paragraph's first line (`first`): the number's block and the text's block are both on that line, so both are given `ParagraphKind::Numbered`, and each is its own paragraph in the writer.
- Root cause: the paragraph the synthesizer read was one (the number and the text are one line of it, `numbered_text` strips the number from it), and the page's blocks were handed on as the page's producer cut them, so the item's kind landed on two blocks and the writer made two paragraphs, the first reduced to nothing by the number it strips. The cut was made where the blocks were given a paragraph, not in the writer, which has no paragraph identity to join them by.
- Evidence: the reading blocks of the first paper (the number and the text are separate blocks, the text block's box starting at its wrapped lines at the margin), the empty numbered paragraphs at exactly the numbers' places, `layout::paragraphs` joining only where a block begins where another ends, and the engine test.
- Scope: any paragraph whose first line is a bare marker (`1.`, `a.`, `(b)`, `iv.`) drawn apart from its text, at any gap or style (the number is often set in a different size or font), numbered or typed, on any page whose lines the synthesizer reads; headings led by a typed letter take the same path. Not covered: a marker followed by text of several styles, whose later runs stay as the page cut them.
- Fix: the marker's block and the text's block are one block (the marker, a space, the text, in the text's style, the union of their boxes), keeping the item's kind, order and measured geometry; the writer then strips the number as it does for any numbered paragraph.
- Fix strategy: repair where the blocks are given their paragraph, in one place, from the synthesizer's own identity of the paragraph and its own marker test, so no number can reach the writer as a block of its own.
- Generalization: the class is "a paragraph's first line is cut into two text objects by the producer", tested at one gap and with the number in another size; every list, point heading and lettered list that has such a number is covered, not the papers' own.
- Regression test: engine tests.rs `a_typed_number_and_its_text_are_one_block_of_the_paragraph`, which also counts the numbered paragraphs of the Word file; the existing text-page structure tests are the check that captions and headings are unchanged.
- Blast radius: Word, HTML and RTF output of text PDFs with typed markers: fewer, whole paragraphs, the number gone from the text of a numbered item as before. Not run here: no Rust build on this Mac; the hosted build and the five-paper rerun are the check.

## The rows of one paragraph are one block: `crates/engine/src/compare.rs` (join_pieces)

Native-Code-First Review:
- Need: the wrapped rows of a paragraph of a Word-made PDF, which the page's blocks cut into a block per row, come out as the one paragraph the synthesizer reads them as.
- Search: crates/engine/src/compare.rs (`native_blocks`, `join_pieces`, `read_pieces`), crates/edit/src/text_regions/grouping.rs (`group_layout`, the `aligned` and `max_gap` tests, `group_reading_blocks`), crates/export/src/layout.rs (`paragraphs`, `WORD_GAP`), crates/export/src/flow.rs (`join_wrapped`, `wraps_into`, `on_one_line`), crates/ocr/src/synthesis.rs (`close`, `Frame::pitch`, `opens_paragraph`, `continues`), crates/engine/Cargo.toml and crates/export/Cargo.toml (no new dependency).
- Native option: the synthesizer's paragraph identity (`Reading::placed`) that the previous step of `native_blocks` already uses, and the export crate's own `on_one_line` and `WORD_GAP`, now exported, for the one rule they share with the writer's run spacing.
- Gap: `group_layout` joins a row to the block above only when the row's left, middle or right edge lines up with the row above and the baseline step fits that block's own leading; a paragraph whose first row starts at a first-line indent and stops short of the wrapped rows lines up on none, and a double-spaced page's step is wider than the block's limit unless two rows repeat it. The writer's `join_wrapped` joins only rows at the same left edge.
- Decision: extend `join_pieces` (the step added for typed numbers) with a second way to put a piece to the paragraph, for a later row in the first piece's own style; no change to `group_layout`, whose blocks are also what the editor selects and rewrites.
- Duplication check: the page-level evidence that decides it (the paragraph the synthesizer read, from the page's own line pitch and right edge) lives in the synthesizer; `group_layout` and `join_wrapped` are not given a second, rival test for the same boundary.

Root-Cause Review:
- Symptom: lines that continue a paragraph came out as one Word paragraph per printed line (a paper of numbered paragraphs: 5 to 6 lines of one numbered paragraph, in about a third of the paragraphs), against one paragraph in the original; the wrapped lines had no number, so the paragraphs read as unnumbered text under an item.
- Reproduction: engine tests.rs `the_rows_of_one_paragraph_are_one_block_whatever_cut_them` (paragraphs with and without a typed number, at two first-line indents, double spaced, the first row stopping short of the rest); before the change each row is its own block.
- Source: crates/edit/src/text_regions/grouping.rs, `group_layout` (the `aligned` test and `max_gap`) gives the reading blocks of a page, and crates/engine/src/compare.rs `native_blocks` hands them on as they came: a paragraph reaches the writer as the blocks the page was cut into.
- Root cause: the block grouping decides a row's membership from two rows (the row above and the one after) and from the block's own leading; the first row of a first-line-indented paragraph is further right than the rows under it, ends short of them, and a block of double spaced rows has a step wider than a single row's allowance, so the rows do not line up and stay apart. The synthesizer reads the whole page (its pitch, its column, its indents) and already said the rows are one paragraph; `native_blocks` took its kind and geometry for each block and not its paragraph.
- Evidence: the page's text objects (a row per block where the baseline step is 2.3 times the type size and the first row's right edge is 19 or more points short of the next row's); the output paragraphs of 12 to 17 words, one per printed line; the touching text objects split inside a line (each run its own row, because same-style objects that touch are separate labels), which also cut one line into two blocks.
- Scope: any paragraph of a text page whose rows are cut into blocks, at any indent, spacing or width: a first-line indent, a hanging or typed number, a page double spaced, a line split by the producer. Not covered: a paragraph whose style changes inside a line (a case name set in italics), which a block cannot hold; its pieces stay as the page cut them, which is what they were.
- Fix: while a paragraph is still one piece, a later row of the same style (size, weight, slant, colour) becomes part of it: on a later line with a word space or the hyphen's join, on the same line spaced as the writer spaces its runs.
- Fix strategy: repair where a page's blocks are given their paragraph, from the synthesizer's identity, so the writer receives the paragraph whole and no rule of the writer is bent; the editor's blocks are not touched.
- Generalization: the class is any producer cut inside a paragraph that the page's geometry still reads as one; the test runs both indents, a typed number, and a plain paragraph, and counts blocks so a row left apart fails it.
- Regression test: engine tests.rs `the_rows_of_one_paragraph_are_one_block_whatever_cut_them`; `a_typed_number_and_its_text_are_one_block_of_the_paragraph` and the text-page structure tests are the check that numbers, captions and headings are unchanged.
- Blast radius: Word, HTML and RTF output of text PDFs: fewer, longer paragraphs where the synthesizer reads rows as one; a paragraph the synthesizer reads wrongly as one (two paragraphs with no gap or indent between) is joined as it reads them. Not run here: no Rust build on this Mac; the five-paper rerun is the check.

## A text page's font family is carried to the Word runs: `crates/export/src/layout.rs` (Block, Cell), `crates/export/src/as_word.rs` (chr)

Native-Code-First Review:
- Need: the runs of a Word file made from a text PDF name the family the PDF drew them in (a serif face stays a serif face), where today every run takes the document's body font.
- Search: crates/export/src/clip.rs:140 (`font_family`, which already turns a `/BaseFont` into a family name), crates/export/src/as_word.rs (`chr`, `styles`, the callers of `chr`), crates/export/src/as_docx.rs (`FONT`), crates/export/src/layout.rs (`Block`, `Cell`, `caption_table`, `tables`), crates/engine/src/compare.rs (`native_blocks`, `synthesized_page`), crates/edit/src/text_regions/grouping.rs (`TextBlock::base_font`), crates/export/Cargo.toml and crates/engine/Cargo.toml (craft-wordmodel `CharProps::font` at the pinned rev, no new dependency).
- Native option: `font_family` is called as it is, and the word model's own `CharProps::font` (the field `styles` already sets for the body font) carries the family; the reading blocks already hold the PDF's `/BaseFont`.
- Gap: neither `Block` nor `Cell` has a field for the font, so the name was dropped where the engine builds the export blocks, and `chr` had nothing to write.
- Decision: extend: one `font` field on `Block` and on `Cell` (set from `TextBlock::base_font`, empty for recognised text) and one argument to `chr`; no second family parser.
- Duplication check: the family comes from the one `font_family` the clipboard already uses; the writer gets no font table or font mapping of its own.

Root-Cause Review:
- Symptom: the Word files of five Word-made papers name no font on any run and only the document defaults say Arial, while the originals are in a serif face, so every paper opens in Arial.
- Reproduction: export tests.rs `a_blocks_font_is_the_family_of_its_runs` (a block with a subset-tagged name writes the family; a block with none writes none) and engine tests.rs `a_text_pages_fonts_reach_the_word_runs` (a page with two fonts).
- Source: crates/engine/src/compare.rs, `native_blocks`: the export block took size, weight, slant and colour from the reading block and not its `base_font`, because `pdfcraft_export::Block` had no field for it; `as_word::chr` then built every run without a font.
- Root cause: the PDF's font name was known to the reader and was dropped at the one place the page's text is handed to the writers, where the block type had nowhere to hold it; the writers cannot recover what they are not given.
- Evidence: the read papers' runs (no font on any run, Arial only in the defaults), the block type's fields, `chr`'s arguments, and the reading blocks' `/BaseFont` (a subset tag and a PostScript name for each paper's text).
- Scope: every run of a text page, in body text, headings, lists, table cells and a caption's cells, in any family a PDF names; recognised (OCR) text has no font and keeps the body font as before.
- Fix: `Block::font` and `Cell::font` hold the `/BaseFont`; `chr` writes the first family `font_family` gives for it as the run's font; a row of one paragraph joins another only when the family is the same (a subset of one font is the same font).
- Fix strategy: carry the value from where it is read to where it is written, through the one struct that crosses the two crates, and derive the family with the helper that exists.
- Generalization: any family name a PDF carries, subset-tagged or not, with or without a style or PostScript suffix, is written as `font_family` reads it; a block with none writes none.
- Regression test: export tests.rs `a_blocks_font_is_the_family_of_its_runs` and engine tests.rs `a_text_pages_fonts_reach_the_word_runs`; every existing literal of `Block` and `Cell` carries an empty font, the existing tests are the check that the body font is kept for them.
- Blast radius: the Word output of every text PDF: runs now name their family (the file's fonts follow the PDF's); HTML, RTF and PowerPoint writers are not changed. A family the reader's machine does not have is substituted by Word as for any file. Not run here: no Rust build on this Mac; the hosted build is the check.

## A row the grouping made a block of by rule stays a paragraph: `crates/edit/src/text_regions/grouping.rs` (group_reading_blocks), `crates/engine/src/compare.rs` (joins)

Native-Code-First Review:
- Need: a dotted-leader entry (a contents line) stays its own paragraph when the rows of a paragraph are put together, as it was before the row join.
- Search: crates/edit/src/text_regions/grouping.rs (`group_reading_blocks`, `leader_entry`), crates/edit/src/text/blocks.rs (`TextBlock`), crates/engine/src/compare.rs (`joins`, `join_pieces`), crates/ocr/src/synthesis.rs (`continues`, `short`, `close`), crates/engine/src/tests.rs `exporting_office_keeps_dotted_leader_entries_as_paragraphs`, crates/edit/Cargo.toml and crates/engine/Cargo.toml (no new dependency).
- Native option: the grouping already decides that a leader entry is one row on its own ("do not merge neighbouring entries"); that decision is kept and handed on, and the synthesizer is left as it is.
- Gap: the decision was dropped at the block: a block has no field that says it is a whole paragraph by rule, and the synthesizer reads two full-width lines a line apart as wrapped text, as it must for a justified paragraph.
- Decision: extend: one flag on `TextBlock` (`standalone`), set where the grouping makes the leader entry's block, and one test in `joins`.
- Duplication check: the leader rule stays in the one place that has it; the join does not learn what a leader is and the synthesizer is given no second line rule.

Root-Cause Review:
- Symptom: the existing test for contents entries failed after the row join: three dotted-leader entries came out as one paragraph.
- Reproduction: engine tests.rs `exporting_office_keeps_dotted_leader_entries_as_paragraphs` (existing), which failed on the hosted build of the row join.
- Source: crates/engine/src/compare.rs, `joins`: the row join trusted the synthesizer's paragraph for blocks whose cut was deliberate, and crates/edit/src/text_regions/grouping.rs, `group_reading_blocks`, which made each entry a block on purpose and recorded nothing of it.
- Root cause: the rows of a leader entry fill the width and stand a line apart, which is also what a justified paragraph's wrapped rows look like, so no geometry tells them apart; the only evidence is the grouping's own rule, and it was discarded when the block was made.
- Evidence: the failing test; the entries' rows (each ends at the page-number column, so none is short); `group_reading_blocks` making each entry its own block.
- Scope: every block the grouping makes one row of by rule (today the leader entries, at any dots, titles or page numbers); blocks cut by geometry alone are joined as before.
- Fix strategy: carry the grouping's decision to the reader that would undo it, as a field set where it is made, instead of teaching the join to recognise dots.
- Regression test: the existing test above, unchanged.
- Blast radius: only leader-entry blocks, which now keep the cut they always had; the editor's blocks are unchanged except for the new field.

## Finding, no source change: the fixture's first row read as a title

Root-Cause Review:
- Symptom: `the_rows_of_one_paragraph_are_one_block_whatever_cut_them` failed at the 144-point indent: the paragraph's rows stayed apart.
- Root cause: the fixture, not the join: a first row of 41 characters starting at 144 points is centred in the text column and under 70 percent of its width, which the synthesizer's `title_shaped` reads as a title, so the paragraph was a heading and its rows are other paragraphs (the 108-point case was wider than that and passed).
- Evidence: `title_shaped` (centred, narrower than 0.7 of the column, one to fourteen words, no closing punctuation) against the fixture's row of 295 points starting at 144; a real first row at that tab stop runs to the margin.
- Fix strategy: the fixture's first row is 50 characters (360 points), as wide as a real first line at that stop, still stopping short of the rows below.
- Regression test: the same test.

## A line led by an item marker opens a paragraph: `crates/ocr/src/synthesis.rs` (continues, opens_item)

Native-Code-First Review:
- Need: an item typed `(c)`, `(3)` or `d)` starts its own paragraph, whatever the line above it, so the row join that trusts the synthesizer's paragraphs does not fold items into the item before them.
- Search: crates/ocr/src/synthesis.rs (`continues`, `role_of`, `decimal_marker`, `marker_led`, `opens_paragraph`, `is_roman_number`), crates/ocr/src/page_layout.rs (`is_list_item`), crates/engine/src/compare.rs (`joins`), crates/ocr/Cargo.toml (no new dependency).
- Native option: `continues` already ends a paragraph at a decimal-numbered line (`Role::Numbered`) and at a line that opens a paragraph by its indent; `marker_led` is the module's marker test and `is_roman_number` its numeral test.
- Gap: a line led by `(c)`, `(3)`, `d)` is `Role::Plain`, so it continued the paragraph above whenever that line was not short, was close and did not stand to the right of it: items of one indent that each fill the line, and an item after a wrapped line that ran to the margin.
- Decision: extend `continues` by one test, `opens_item`, built on the token `marker_led` already reads (split out as `marker_token`); numbers in any marker form, a letter or numeral only in brackets or before `)`.
- Duplication check: no second marker parser; the rule sits in the one function that says whether a line continues a paragraph.

Root-Cause Review:
- Symptom: after the row join, memo items (c) to (f) and notice items (3) and (5), each its own paragraph in the original, were folded into the paragraph before them; the previous build kept them apart.
- Reproduction: ocr synthesis tests `a_line_led_by_an_item_marker_opens_a_paragraph` (four items that each fill the line come out as four paragraphs; a wrapped line that starts with a name, a year or a letter and full stop stays one).
- Source: crates/ocr/src/synthesis.rs, `continues`, the `Numbered | Plain` against `Plain` arm: it asked whether the line above was short, whether the lines were close and whether the line sat to the right of it, and never whether the line itself opens an item.
- Root cause: the synthesizer's paragraph grouping was wrong at an item start (it merged items), and the page's own block boundary was what had hidden it; the row join exposed it by trusting the grouping.
- Evidence: the notice's lines 28 to 37 (items start at one left edge, each wrapped line hangs further right, an item's last line ending at 442 is not short), the memo's items at one left edge with one-line items ending at the margin; both fold under that arm.
- Scope: any typed item marker on a flowing line, on scans and text pages alike: `(a)`, `(iv)`, `3)`, `3.`; a line starting with a name or an initial (`J.`, `Dr.`) or a bracketed year does not open an item. Not covered: a wrapped line that begins with a bracketed single letter or number (it opens an item here).
- Fix strategy: correct the grouping at its source, so the join trusts a right grouping; the dotted-leader case is a different kind of evidence (no marker, no geometry) and stays with the block flag from the previous change.
- Regression test: the ocr test above; the existing numbered-item and wrapped-line tests are the check that the earlier rules hold.
- Blast radius: scanned pages as well as text pages: an item typed `(a)` after a full line is a new paragraph, as it is in the paper; the benchmark rerun on the five papers is the check. Not run here: no Rust build on this Mac.

## An item marker opens a paragraph only after an item has ended: `crates/ocr/src/synthesis.rs` (opens_item)

Root-Cause Review:
- Symptom: review of the item-marker rule: a wrapped line that starts with a bracketed number inside a sentence ("thirty" at a line's end, "(30) days" at the next one's start) would be cut off as a new paragraph, on every text page and every scan.
- Reproduction: ocr synthesis test `a_line_led_by_an_item_marker_opens_a_paragraph`, extended: a line ending "thirty" or "one" followed by "(30)" or "(1)" is one paragraph; a line ending "; and", "or" or ":" followed by "(3)", "(b)" or "(1)" is two.
- Source: crates/ocr/src/synthesis.rs, `opens_item` and its call in `continues`: the rule looked at the new line's token alone.
- Root cause: an item marker opens an item because the item before it ended; the rule took the marker as the whole evidence and left out the other half, the end of the line above, so a bracketed number after a word that leaves the sentence open was read as an item.
- Evidence: the d94121b `text_lines` of the memo and the notice: each of the lines led by (b) to (g), and by (2) to (5), follows a line ending in a semicolon, a colon, or "and" (all with trailing spaces), so the end of the previous line is present in every item that mattered.
- Scope: any line led by a typed marker; it now opens a paragraph only when the line above ends in `;`, `:` or a full stop, or its last word is "and" or "or". A comma does not end an item: in-line enumerations ("(1) x, (2) y") wrap at the marker.
- Fix strategy: pass the line above into `opens_item` and require both halves.
- Regression test: the extended test above.
- Blast radius: only the lines the rule touched; an item after a line that ends otherwise (no punctuation) joins the paragraph above, as before the previous commit. Not run here: no Rust build on this Mac.

## The blocks of one paragraph are the runs of one Word paragraph: `crates/export/src/layout.rs` (paragraphs, Block::paragraph), `crates/engine/src/compare.rs` (link_runs)

Native-Code-First Review:
- Need: a paragraph whose style changes inside it (an italic case name, a bold or underlined phrase) and whose lines wrap back to the margin comes out as one Word paragraph of several runs, each in its own style.
- Search: crates/export/src/layout.rs (`paragraphs`, `continued_from`, `Run`, `flowing_paragraphs`), crates/export/src/flow.rs (`join_wrapped`, `wraps_into`), crates/export/src/as_word.rs (`paragraph`, which already writes a paragraph's runs each in the style of its block), crates/engine/src/compare.rs (`native_blocks`, the previous `join_pieces`), crates/export/Cargo.toml and crates/engine/Cargo.toml (no new dependency).
- Native option: the writer already builds a paragraph from several runs and styles each (`Run`, `chr`); the reader already gives each block the synthesizer's paragraph for its kind and order; the export crate's `on_one_line` and `WORD_GAP` are the run spacing's own tests.
- Gap: `continued_from` links blocks only where one starts where another ends on the same line, so a wrapped line that starts left of the end of the line above can never be linked, and a block holds one style, so `join_pieces` could join only a paragraph that was still one style.
- Decision: extend, and delete: `Block::paragraph` carries the reader's paragraph, `paragraphs` makes the blocks that share one the runs of one paragraph in the order given (the geometric path is kept for blocks with none), `join_wrapped` leaves two paragraphs the reader kept apart, and the engine only tells each run how it meets the one before it (`link_runs`); `join_pieces` with its label and row joins and the `marker_led` export are removed.
- Duplication check: one mechanism makes a paragraph out of its blocks; the typed number is now simply the first run of its paragraph, which `without_typed_number` already strips, so the label join is gone as well.

Root-Cause Review:
- Symptom: 45 read paragraphs across the five papers continue an original paragraph: every paragraph with an italic, bold or underlined phrase was cut into a Word paragraph per style run or per wrapped line.
- Reproduction: engine tests.rs `a_paragraph_with_an_italic_phrase_is_one_word_paragraph_of_several_runs` (three lines, an italic phrase in the middle one) and export tests.rs `blocks_of_one_producer_paragraph_are_its_runs_in_the_order_given`.
- Source: crates/export/src/layout.rs, `paragraphs` / `continued_from`: a paragraph's blocks are linked by their boxes alone.
- Root cause: the reader decides what is one paragraph (from the page's pitch, margins and indents) and the writer decides again from block boxes; a block's box is the union of its rows, so a block that begins on a wrapped line stands left of the end of the block before it and no box rule can link them; the reader's answer was not handed to the writer.
- Evidence: the five papers' splits (splitmap) are all of this kind in the body (italic case names, bold or underlined phrases) and the previous join could only join pieces of one style.
- Scope: every text page: any paragraph of several styles, at any wrap, indent or number; scans are unchanged (their blocks carry no paragraph and are already one block a paragraph); blocks the grouping made a paragraph of by rule (leader entries) are given none and keep the geometry.
- Fix: `Block::paragraph` is set from the synthesizer's paragraph for a text page's blocks; the writer links by it; the reader sets the space after a run that is followed by one on a later line (a hyphen at the break joins the word) or by one a word space away on the same line.
- Fix strategy: pass the reader's answer to the writer where it already builds runs, rather than make a second guess from boxes or merge blocks the one-style Block cannot hold.
- Regression test: the two tests above; `a_paragraph_the_page_cut_into_text_objects_is_one_word_paragraph` (numbered and plain, two indents) replaces the block-count tests of the previous joins.
- Blast radius: Word, HTML and RTF output of text PDFs: fewer paragraphs, runs in their own styles; PowerPoint reads the same runs. A paragraph the synthesizer reads wrongly as one is written as one. Not run here: no Rust build on this Mac.

## A caption cell's wrapped title is one paragraph: `crates/engine/src/compare.rs` (native_blocks)

Root-Cause Review:
- Symptom: the right caption cell of a text paper is 7 paragraphs for a wrapped title, 3 in the original.
- Reproduction: the notice's caption; the engine caption tests are the check (no new fixture: the cut is the caption lines' own).
- Source: crates/engine/src/compare.rs, `native_blocks`: a block holding several rows is cut where the synthesizer's paragraph changes, and the synthesizer makes every caption line a paragraph, so a title the grouping made one block was cut into a block per row.
- Root cause: for a caption the synthesizer has no paragraph evidence (its caption rows are a paragraph each by construction, to put the columns in cells), and the grouping's block is the evidence that holds; the cut replaced it with a guess.
- Scope: caption columns of text pages; a scan's caption is unchanged.
- Fix strategy: a block whose first row is a caption column is not cut.
- Regression test: the existing caption tests in engine tests.rs and `a_text_pages_caption_runs_make_one_paragraph_per_row`.
- Blast radius: caption cells of text pages hold one paragraph per block.

## A heading's last word on a line of its own: `crates/ocr/src/synthesis.rs` (continues)

Native-Code-First Review:
- Need: a heading of capitals whose last word wrapped onto a line of its own is one heading.
- Search: crates/ocr/src/synthesis.rs (`continues`, `heading_shaped`, `role_of`, `close`, `font_agrees`).
- Native option: the heading arm of `continues` joins a wrapped heading's lines; a one-word line is `Role::Plain` since a heading is two words or more.
- Gap: the arm needs both lines to be headings, so the last word of a wrapped heading was left out.
- Decision: extend `continues` by one arm for a capitals word of two letters or more of the same height, close under a heading line.
- Duplication check: the one place a heading's lines are joined.

Root-Cause Review:
- Symptom: a two-word-or-more heading that wrapped left its last word alone on a line, a paragraph of its own.
- Root cause: `heading_shaped` demands two words so that a single capitalised word is no heading, and `continues` took that line test for the whole line's role.
- Source: crates/ocr/src/synthesis.rs, `continues`.
- Evidence: a paper's two-line heading whose last line is a single word.
- Scope: any heading whose last line is one capitals word, in the heading's size and a line below.
- Fix strategy: let such a word continue the heading above.
- Regression test: ocr `a_headings_last_word_on_its_own_line_is_part_of_it`.
- Blast radius: scanned and text pages: a single capitals line under a heading line joins it.

## Finding, no change: short bold lines typed as headings

A bold one-line "VIA ECF", a signature block's business name and a bold body line are typed as section headings because `heading_shaped` takes capitals and two words, and the engine's `unemphasised` test keeps what is bold; nothing asks whether body text follows. The rule that would (a heading is followed by body text, a numbered item or another heading, and not by short address lines) changes the synthesizer for scans as well, so it is left for the next round with the benchmark rerun as the check.

## Bullets, lettered items, columns on one baseline and typed markers: `crates/ocr/src/synthesis.rs` (opens_item), `crates/export/src/flow.rs` (is_bullet), `crates/engine/src/compare.rs` (link_runs)

Native-Code-First Review:
- Need: after the writer trusted the reader's paragraphs, four groupings that the page's blocks used to hide came out: bullet-led lines folded into the line above, a lettered item folded into the one before it, a caption's party line and the title beside it made one paragraph, and a typed marker keeping its own size; and a number column read as a table.
- Search: crates/ocr/src/synthesis.rs (`opens_item`, `marker_token`, `continues`, `is_roman_number`), crates/export/src/flow.rs (`BULLETS`, `DASHES`, `is_bullet`, `bullet_items`, `list_item`), crates/export/src/layout.rs (`tables`, which leaves out the bullets of `bullet_items`), crates/engine/src/compare.rs (`link_runs`), crates/ocr/Cargo.toml and crates/export/Cargo.toml (the export crate already depends on the ocr crate, no new dependency).
- Native option: the bullet glyph list moves to the ocr crate (`BULLETS`, one list, used by the export crate as before) and `opens_item` reads it; `is_bullet` already keeps list markers out of table detection and pairs them with their text, and a typed number is a marker of the same kind (`is_item_marker`, built on the token test the synthesizer has); the writer's run styles carry the marker's own style.
- Gap: the synthesizer knew no bullets; `is_bullet` knew only one-glyph bullets, so once the typed number was no longer merged into its text the number column and the first-line column read as a two-column table; `link_runs` did not know that two blocks of one reader line can be two columns.
- Decision: extend: `BULLETS` and `is_item_marker` exported from the ocr crate, `opens_item` takes a bullet at any line and a lower case letter and full stop after an ended item, `is_bullet` takes a typed marker, `link_runs` splits a paragraph's blocks into columns and sets a marker's style from its text.
- Duplication check: the one bullet list (moved, not copied); the one marker token test; the column rule lives in the one function that decides how runs meet.

Root-Cause Review:
- Symptom: (1) three bullet items of a list came out as one paragraph; (2) on the real papers lettered item "b." was folded into "a.", a caption's party line and the title beside it became one paragraph (heading score 100 to 50), and size and bold scores fell (100 to 92, 100 to 96); (3) a fixture of numbered paragraphs came out as a table of numbers and first lines.
- Reproduction: ocr tests `a_line_led_by_an_item_marker_opens_a_paragraph` (bullets, `b.` after `; and`, an initial that stays), engine tests `blocks_a_gutter_apart_on_one_line_are_not_one_paragraph` and `a_paragraph_the_page_cut_into_text_objects_is_one_word_paragraph`, and the existing automation test for a bulleted list.
- Source: (1)(2 lettered) crates/ocr/src/synthesis.rs `opens_item`, which knew only numbers and bracketed letters; (2 caption) crates/engine/src/compare.rs, where blocks inherited the reader's paragraph although the reader forms lines along a baseline across the whole page; (2 size) a typed marker kept the size and weight of its own text object, which the earlier join had replaced by the text's; (3) crates/export/src/flow.rs `is_bullet`, which paired and excluded only one-glyph bullets.
- Root cause: in each the wrong value came from an assumption the earlier block cut had covered: that a line opens an item only by a number, that the reader's line is one column, that a marker is part of the text, that a number column is a table column. The writer had been given the reader's paragraphs and the reader's rules were the page's blocks' geometry in disguise.
- Evidence: the failing automation test (items end in a semicolon, each led by U+F0B7); the complaint caption's lines (the party line and the title start on one baseline, 141 points apart); the CI failure of the numbered fixture (every block its own table cell); the size scores of lettered labels set at the label's 11.04 points.
- Scope: any bullet or lettered item, any producer that draws a number apart from its text, any page whose paragraphs stand in columns on shared baselines. Not covered: a table whose first column is typed numbers (it reads as a list).
- Fix strategy: correct each where it is made: the synthesizer's item rule, the bullet and marker test, the run linking.
- Regression test: the tests above; `a_paragraph_the_page_cut_into_text_objects_is_one_word_paragraph` also guards the table.
- Blast radius: scans and text pages (bullets and lettered items now open a paragraph in the synthesizer); text pages only for the column split and marker style; a table whose first column holds typed numbers. Not run here: no Rust build on this Mac.

## Lines are formed across a gutter nowhere: `crates/engine/src/compare.rs` (read_pieces), `crates/ocr/src/synthesis.rs` (close)

Native-Code-First Review:
- Need: text a gutter apart on one baseline (a caption's party line and the title beside it) is two lines of the synthesizer, so two paragraphs, as the page's own layout analysis already reads it.
- Search: crates/ocr/src/page_layout.rs (`cluster_lines`, `joins_row`, `WORD_GAP`, `caption_columns`), crates/engine/src/compare.rs (`read_pieces`, `line_rect`), crates/ocr/src/synthesis.rs (`close`, `continues`, `Frame::of`), crates/ocr/Cargo.toml and crates/engine/Cargo.toml (no new dependency).
- Native option: `joins_row` is the rule `analyze_page` forms its lines by, a horizontal gap of at most four line heights; its gap half is split out as `within_row_gap` (the same constant, used by `joins_row` itself) and exported; `read_pieces` keeps the stream-order line formation it has and asks the same gap question of each word.
- Gap: `read_pieces` formed its own lines by baseline alone and so put both columns of a caption row into one line; `close` accepted two lines on one baseline as a line spacing apart.
- Decision: extend: the gap test in `read_pieces` and a downward-advance test in `close`; the engine's column split in `link_runs` is kept until the benchmark says it is not needed.
- Duplication check: one gap constant and one gap function; no second line rule.

Root-Cause Review:
- Symptom: a caption's party line and the heading beside it were one paragraph, and the heading's score fell from 100 to 50.
- Reproduction: engine tests.rs `a_party_line_and_a_heading_on_one_baseline_are_two_paragraphs` and ocr synthesis `two_lines_on_one_baseline_are_two_paragraphs`.
- Source: crates/engine/src/compare.rs `read_pieces` formed a line from any words on one baseline, however far apart; crates/ocr/src/synthesis.rs `close` accepted a gap down to minus one line height, so rows on one baseline were a line spacing apart.
- Root cause: the line was the wrong unit: the synthesizer's lines are the base of its paragraphs, its page frame (column edges, centring, short lines) and `caption_columns`, which wants one line per column row, and a line across a gutter hid the columns from all three; `analyze_page` already forms its lines with a gap rule and the reader dropped it.
- Evidence: caption_columns' own tests (one line per column row, the right column found where a line stands higher than the one before it), its doc (left column to its end, then the right), `cluster_lines` and `joins_row`, and the benchmark: the party line and title on one baseline, 141 points apart.
- Scope: any text page whose rows stand in columns on one baseline (captions, signature blocks, two-column text); scans share `read_pieces` and are changed only where consecutive recognised words stand a gutter apart on one baseline.
- Fix strategy: form the lines by the gap rule the layout analysis uses, and make `close` mean what it says (a line spacing below).
- Regression test: the two tests above; the caption_columns tests, which already give one line per column row, and the existing caption tests are the check.
- Blast radius: text pages with columns on shared baselines; a scan whose recognised words alternate between columns on one baseline. Not run here: no Rust build on this Mac.

## A line back at a hanging item's marker edge opens the next item: `crates/ocr/src/synthesis.rs` (continues, returns_to_hang)

Native-Code-First Review:
- Need: a lettered item whose last word carries no punctuation is still ended by the next marker, which stands back at the first line's edge after lines that stood right of it.
- Search: crates/ocr/src/synthesis.rs (`continues`, `opens_paragraph`, `opens_item`, `PARAGRAPH_INDENT`, `Builder::flowing`, `geometry`), crates/ocr/Cargo.toml (no new dependency).
- Native option: `opens_paragraph` already reads one left edge (a first-line indent to the right opens a paragraph) and `geometry` already reads a hanging indent (a first line left of the wrapped ones) with `PARAGRAPH_INDENT`.
- Gap: `continues` sees only the line above, which for a third line is a wrapped line, so the hanging shape (first line at the margin, lines right of it, then a line at the margin) cannot be seen.
- Decision: extend: `continues` gets the paragraph's first line and `returns_to_hang` compares left edges against it.
- Duplication check: the same threshold and the same left-edge reading as `opens_paragraph` and `geometry`.

Root-Cause Review:
- Symptom: item "b." of a hanging lettered list was folded into "a." when "a." ended in a rule number (no punctuation), so the ending test had nothing to read.
- Reproduction: ocr synthesis `a_line_back_at_the_marker_edge_ends_a_hanging_item` (hanging items with no ending punctuation: two paragraphs; a first line indented right of the lines under it: one).
- Source: crates/ocr/src/synthesis.rs, `continues`, which decided from the line above and the line itself only.
- Root cause: the evidence that ends a hanging item is geometric and sits in the paragraph's first line (the margin the next marker returns to), which the line-pair rule never saw; the text-ending rule is a second, weaker sign.
- Evidence: a paper's last page: "a." at 144 with its text at 162, its wrapped line at 162, then "b." back at 144, and likewise "c."; the item's last word is a number.
- Scope: any hanging paragraph (marker or number at the margin, text and wrapped lines at a tab stop) followed by a line at the margin, with or without punctuation, on scans and text pages; a first-line-indented paragraph (second line left of the first) is not that shape.
- Fix strategy: pass the first line of the run into `continues` and end the run where a line comes back to its edge after lines at least an indent to the right.
- Regression test: the ocr test above; the existing wrapped-item and indent tests are the check.
- Blast radius: paragraphs with a hanging shape; a continuation line at the margin after hanging lines now opens a paragraph. Not run here: no Rust build on this Mac.

## The hang is measured by the page's edge tolerance: `crates/ocr/src/synthesis.rs` (returns_to_hang)

Root-Cause Review:
- Symptom: the previous rule did not fire on the real list: its hang is 18 points at a line 13.3 high, and the threshold it used (a first-line indent, 1.5 line heights, 19.95 points) is larger.
- Reproduction: ocr synthesis `a_line_back_at_the_marker_edge_ends_a_hanging_item`, now with an 18 point hang at 13.3 points a line (the first form passed at a 30 point hang at 12 points).
- Source: crates/ocr/src/synthesis.rs, `returns_to_hang`: it asked whether the continuation lines are an indented paragraph's distance right of the first line, which is the question `opens_paragraph` asks of a first line, and not whether they stand at another edge.
- Root cause: two different questions shared one threshold: "is this line indented like a paragraph's first line" and "do these lines stand at the same left edge"; the page already answers the second by `EDGE_SHARE` times the body line height (the tolerance its column edges are found by), and a quarter-inch hang is well beyond it.
- Evidence: the measured page (marker column 144, text column 162, lines 13.3 high, tolerance 6.65 points) and `Frame::of`'s use of `EDGE_SHARE`.
- Scope: any hang larger than alignment noise (half a line height), at any type size; a first line indented right of the lines under it is still not a hang.
- Fix strategy: compare the left edges by `EDGE_SHARE * body_height` both ways: continuation lines right of the first beyond it, the new line back within it.
- Regression test: the test above.
- Blast radius: as the previous entry; the smaller threshold ends a paragraph for a hang smaller than a first-line indent as well. Not run here: no Rust build on this Mac.

## A recognised line is below the one above by its middle, not by its box: `crates/ocr/src/synthesis.rs` (close)

Native-Code-First Review:
- Need: `close`'s test that a line is below the one before it holds for a recognised (scanned) line, whose box is far taller than its text.
- Search: crates/ocr/src/synthesis.rs (`close`, `Frame::of`, `Frame::body_height`, `Placed::height`), crates/engine/src/compare.rs (`synthesized_page`, `read_pieces`), crates/ocr/Cargo.toml (no new dependency).
- Native option: `Frame::body_height` is the page's median line height, already what `Frame::enlarged` and the edge tolerance are measured by.
- Gap: the test took half of the line's own height as the least advance, and a recognised line's own height is not the type size.
- Decision: extend `close`: the advance is the distance between the two lines' middles, measured against half of `body_height`.
- Duplication check: no new constant; the page's body line height is the measure its other tests already use.

Root-Cause Review:
- Symptom: after the line-below rule, two scanned papers of the 2011 set had 25 and 23 more paragraphs, about 16 per paper cut in mid-sentence (the next paragraph starts lower case, the line above does not end).
- Reproduction: ocr synthesis `a_tall_line_box_under_the_line_above_is_still_the_next_line`; and on the scan itself (one page re-read after recognition) the cut falls at the third line of an item and at lines whose boxes are 25 points high.
- Source: crates/ocr/src/synthesis.rs, `close`: `line.top - prev.top > 0.5 * height` with `height` the line's own box height.
- Root cause: the rule compared an advance with a height that, for a recognised line, is the height of its tallest mark; a line of 12.7 points of type had a box 25.0 high (445.8 to 470.8), whose top stands only 10.7 below the line above's top (435.1), against a limit of 12.5, so a line one spacing down (middles 14.4 apart) was taken for one on the same baseline.
- Evidence: the measured blocks of the re-read page: the third line of an item (top 445.8, height 25.0, under a line whose top is 435.1) and the fourth line of another (top 607.1, height 24.7, under a line at 597.5), both cut; lines with boxes about 12.7 high are not; the same-baseline test case has equal middles.
- Scope: any recognised line whose box is inflated; text pages, whose boxes are the type's, are unchanged in effect.
- Fix strategy: measure the advance between the lines' middles, against the page's body line height.
- Regression test: the ocr test above; the same-baseline caption tests are the check that equal middles still do not continue.
- Blast radius: scanned pages: a line whose middle is under half a body line height below the one above is on its baseline, otherwise it is the next line. The 2011 scans' rerun is the check. Not run here: no Rust build on this Mac.

## A gutter is a channel the neighbouring rows keep clear: `crates/engine/src/compare.rs` (read_pieces)

Native-Code-First Review:
- Need: a row is cut into lines only at a gutter (a channel of white space the rows above and below keep clear), not at any wide gap on one line.
- Search: crates/ocr/src/reading_order.rs (`gutter`, `read`, the `clear` test: a line crosses a gutter when it reaches `OVERHANG` line heights past it on both sides), crates/ocr/src/page_layout.rs (`within_row_gap`, `caption_columns`, `same_block`), crates/engine/src/compare.rs (`read_pieces`), crates/ocr/Cargo.toml and crates/engine/Cargo.toml (no new dependency).
- Native option: the reading order already defines a gutter this way (the gap in a row, and lines on either side that do not cross it), and `within_row_gap` is the width rule; both are reused as definitions here, the first as the crossing test on the neighbouring rows' extents.
- Gap: the width rule alone cut printed forms at their fill-in blanks (a line of a form with a blank in it), four new breaks on one scan.
- Decision: extend `read_pieces`: rows by baseline first, then a cut at a gap `within_row_gap` refuses only when neither neighbouring row crosses the middle of the gap.
- Duplication check: the crossing test is the reading order's, applied to rows of this module's own words; no second width constant.

Root-Cause Review:
- Symptom: the printed-form lines of a scanned order broke at their blanks: four breaks new against the round before (the next paragraph starts lower case after an unended line).
- Reproduction: engine tests.rs `a_blank_in_a_sentence_is_no_gutter_and_a_column_gap_is` (a blank on the middle line of three runs of one paragraph stays one; two columns of three rows give no paragraph holding both) and `a_party_line_and_a_heading_on_one_baseline_are_two_paragraphs`.
- Source: crates/engine/src/compare.rs, `read_pieces`: a gap wider than four heights on one baseline began a new line.
- Root cause: the rule took the width of a gap for what a gutter is; a gutter is a vertical channel through several rows, and a fill-in blank is a gap in one row that the rows above and below run across.
- Evidence: the four breaks all stand at a blank wider than four heights (a word or two before a blank), in lines whose neighbours run across it; the caption's party line and title, 141 points apart, have neighbours (the line above and below) that keep clear of it.
- Scope: any text or recognised page with a wide gap in a line: blanks, tab leaders, a date beside a signature; they are lines of one row unless the rows above and below keep the gap clear.
- Fix strategy: take the gutter from the neighbouring rows, as the reading order does.
- Regression test: the tests above.
- Blast radius: text and scanned pages: rows with a wide gap that a neighbouring row runs across stay one line; a gap with an empty channel on both sides is cut as before. Not run here: no Rust build on this Mac.

## The column split in link_runs is removed: `crates/engine/src/compare.rs` (link_runs)

Root-Cause Review:
- Symptom: a sentence with a blank filled in on one line, which the reader kept as one line and one paragraph, still came out as two Word paragraphs, the text after the blank apart from the text before it (ordered after the line below it).
- Reproduction: engine tests.rs `a_blank_in_a_sentence_is_no_gutter` (it failed on the hosted build with the blank's right-hand piece in a paragraph of its own).
- Source: crates/engine/src/compare.rs, `link_runs`: the split of a paragraph's blocks into columns where two sit more than five sizes apart on one line, added before the reader formed its lines by the gutter rule.
- Root cause: the same wrong value made at two places: the reader's gutter rule now decides what a gutter is (a channel the neighbouring rows keep clear) and the downstream split took any wide gap for one, so a blank was cut by the older rule after the newer one had kept it whole; the downstream split corrected a grouping that the reader now gets right.
- Evidence: the failure's paragraphs (the right-hand piece of the blank line standing alone, the line below joined to the blank's left piece); the party line and title case, which the reader's rule now keeps apart by itself.
- Scope: any run of a paragraph a wide gap from the one before it on one line: blanks, tabs, a date beside a signature.
- Fix strategy: delete the split and the constant; `link_runs` only says how two runs meet.
- Regression test: the test above, and `a_party_line_and_a_heading_on_one_baseline_are_two_paragraphs`, which now rests on the reader's rule alone.
- Blast radius: text pages whose stream interleaves two columns row by row and whose gutter is not kept clear by a neighbouring row (not seen on the papers). Not run here: no Rust build on this Mac.

## A row follows the baseline word by word: `crates/engine/src/compare.rs` (read_pieces)

Native-Code-First Review:
- Need: a skewed page's line is one line, however far its baseline drifts along it.
- Search: crates/engine/src/compare.rs (`read_pieces`, the row loop), crates/ocr/src/page_layout.rs (`cluster_lines`, `joins_row`, which compare a word with the line's extent), crates/ocr/src/synthesis.rs (`close`), crates/engine/Cargo.toml (no new dependency).
- Native option: the row test already exists (a word's middle against the line's by 0.6 of its height); only the line it is compared with changes.
- Gap: the word was compared with the first word of the row, so a baseline that drifts more than 0.6 of a height over the line (a skewed scan, a drift of ten points in a line of nine words) cut the row where the drift passed it.
- Decision: extend: compare each word with the word before it in the row.
- Duplication check: one row rule, with one reference.

Root-Cause Review:
- Symptom: against the round before the line-below rule, four mid-sentence breaks in the 2011 scans (a line's last word or two cut off at four lines of the two scans): the last word or two of a line began the next line's paragraph.
- Reproduction: engine tests.rs `a_baseline_that_drifts_along_a_line_does_not_cut_the_line` (three lines of words, each its own block, whose baseline drifts 1.1 points a word).
- Source: crates/engine/src/compare.rs, `read_pieces`: `(centre(word) - centre(first word of the row)).abs() <= 0.6 * height`.
- Root cause: a baseline is the line a word stands on, and a skewed page's moves along the line, so the first word is no reference for the last: two neighbouring words (middles 335.7 and 338.3) are one baseline, but the last is 9.3 under the row's first word (middle 329.1), over 0.6 of its 13.8 height; the row was cut there, and the word began the next row, where the line below stands. The line-below rule then found the new row's middle (342.8) only 9.6 under the row above (333.2), under half the page's line height, and cut the paragraph. The rule had always cut the row there; it showed only once the paragraph's lines were tested to be below each other.
- Evidence: the measured recognised words of the four lines: a line end at 593.3 against 585.1 for the row's first word (0.6 of 12.0 is 7.2), another at 519.95 against 511.35 (0.6 of 14.3 is 8.58 against 8.6), and the extents above; each cut at the first word that drifts past the limit.
- Scope: any page whose baseline drifts along a line by more than 0.6 of a height (scans, skewed or curled; not text pages, whose rows are whole blocks).
- Fix strategy: follow the baseline, comparing each word with the one before it.
- Regression test: the test above.
- Blast radius: a row is now broken where a word leaves the baseline of the word before it, not of the first; a very curved baseline is followed whole. Not run here: no Rust build on this Mac.

## An exhibit label is the line, not its first word: `crates/ocr/src/page_layout.rs` (is_exhibit_label)

Root-Cause Review:
- Symptom: a sentence that wrapped so one of its lines opens with the word and a letter or number of an exhibit was cut out of its paragraph twice, once before the line and once after it (two extra paragraphs for one letter), in a memo of a text PDF.
- Reproduction: synthesis.rs `a_wrapped_line_opening_with_an_exhibit_letter_stays_in_its_paragraph` (four lines, the second opening with the word, a letter and a full stop, then more sentence), and page_layout.rs `an_exhibit_label_is_the_line_and_a_sentence_opening_with_the_word_is_not`.
- Source: crates/ocr/src/page_layout.rs, `is_exhibit_label`: true for any line that starts with the word and then a digit or a lone capital, whatever follows. Its two callers, `classify` (region kind) and synthesis.rs `role_of` (line role), take the answer as it stands.
- Root cause: the definition of a label was taken from the head of the line. A label is the whole line (the word and its number or letter, alone or before a dash or colon and a title); a line where more sentence follows the letter is prose. `continues` never continues into or out of `Role::Exhibit`, so a wrongly typed prose line was cut at both ends.
- Evidence: geometry and counts only: one paragraph of four full lines became three paragraphs (the lines above, the one line, the lines below); the line's box lies in the column's edges, at the page's pitch, and ends at the right margin, so no geometry set it apart.
- Scope: every line that opens with the word and a letter or digit and continues as a sentence, in a text region or in the first line of a region (`classify`); labels alone on a line, and labels before a dash or colon and a title, are unchanged.
- Fix strategy: fix the definition where both callers read it: the text after the number or letter must be empty (or marks only) or begin with a dash or colon.
- Regression test: the two tests above: labels `EXHIBIT A`, `Exhibit 3`, `Exhibit 12`, `Exhibit C – Lease`, `Exhibit 7A` stay labels; sentence openings with a full stop, a comma or a verb after the letter, and `Exhibits`, are prose.
- Blast radius: the exhibit label region and role on scanned and text pages; a cover line written `Exhibit A (continued)` is no longer a label, which reads as a sentence line. Not run here: no Rust build on this Mac.

## A title has edges of its own: `crates/ocr/src/synthesis.rs` (title_shaped, mark_shared_edges)

Native-Code-First Review:
- Need: the role of a line decided with the lines beside it, so a block set in from both margins is not read as a run of centred titles.
- Search: crates/ocr/src/synthesis.rs (`role_of`, `title_shaped`, `Frame::centred`, `column_edge`, `returns_to_hang`, `close`, `synthesize_with_lines` where the flowing lines are gathered), crates/ocr/src/page_layout.rs (`same_block`), crates/ocr/Cargo.toml (no new dependency).
- Native option: the edge tolerance (`EDGE_SHARE` of the body's line height) that the column's edges and `returns_to_hang` already use, and `close` for the next line down; both are reused as they are.
- Gap: `role_of` sees one line, and `flowing` hands lines to `continues` and `opens_paragraph` which call it again; nothing records that a line stands at a neighbour's left edge.
- Decision: extend: one field on the private `Placed` set once over the gathered flowing lines by one small function, read by `title_shaped`, so every later `role_of` call (in `continues`, `opens_paragraph`, `run`) agrees without a second rule.
- Duplication check: not a second centring test; `Frame::centred` is untouched, and the heading levelling and `push()`'s `centred` still read it for headings only (a line that is no longer title-shaped is not a heading).

Root-Cause Review:
- Symptom: a block quotation set about an inch in from both margins, a relief item's wrapped lines, and a signature block each came out partly as centred headings (written to Word centred, not indented), and the last line of each, which ends as a sentence or in a conjunction, broke off as a paragraph of its own.
- Reproduction: synthesis.rs `a_block_set_in_from_the_margins_is_not_a_run_of_centred_titles`: four-line blocks at an indent on both sides and at an indent with a narrower right inset (last line short, ending in a full stop, or in `; and`), between body lines at the margin, and a two-line title of unequal lines.
- Source: crates/ocr/src/synthesis.rs, `title_shaped` (reached from `role_of`): a line is a title when its own centre is near the column's, it is narrower than 0.7 of the column, has at most 14 words and does not end in punctuation.
- Root cause: a title was judged from one line alone. A block set in from both margins puts every line's centre near the column's, whatever the line's length, so each passes; the title evidence that is missing is the neighbours: lines of a block share a left edge, a title set in the middle has edges of its own. The last line of the block, which ends as a sentence, fails the test and is `Role::Plain`, and `continues` never takes a `Plain` line after a `Label`.
- Evidence: geometry only: a block of four lines at left 144 and right 468 in a column 72 to 540, the last line from 144 to 234; a block at left 212 whose last line runs 212 to 490; a signature block at left 288 whose last line, one word, runs 288 to 339. Each line's left edge is within half a body line height of the line before or after it; the two lines of a real title differ by half the difference of their lengths.
- Scope: the class of blocks of two lines or more set in from the margins by a fixed amount whose lines are mixed case or capitals-free, narrower than 0.7 of the column and without closing punctuation; all-capitals lines are still headings by their own test (`heading_shaped`), and a one-line title has no neighbour at its edge.
- Fix strategy: put the neighbour evidence where the role is decided: mark each gathered line that shares a left edge with the next line up or down (`close`), and let `title_shaped` refuse such a line.
- Regression test: the test above, and the two existing tests it must keep passing, `a_centred_title_in_body_size_is_a_centred_heading` and `centred_headings_stand_above_those_at_the_margin`.
- Blast radius: a centred title of two or more lines whose lines have the same width reads as a block at an indent (capitals aside, such a title is rare); every other centred title is unchanged. Not run here: no Rust build on this Mac.

## A full stop after "No." ends no item: `crates/ocr/src/synthesis.rs` (opens_item)

Native-Code-First Review:
- Need: to tell a full stop that ends a sentence from one that ends an abbreviation naming the number after it.
- Search: crates/ocr/src/synthesis.rs (`opens_item`, `marker_token`, `is_item_marker`, `BULLETS`), crates/ocr/src/page_layout.rs (`is_list_item`), crates/ocr/Cargo.toml (no new dependency).
- Native option: `opens_item` already decides what ends an item and what a marker is; only its idea of an ended item changes.
- Gap: no function in the crate knows an abbreviation's full stop from a sentence's.
- Decision: one small private function beside `opens_item`, `names_number`, a fixed list of the abbreviations that take a number (`No.`, `Nos.`, `Vol.`, `p.`, `pp.`, `para.`, `Art.`, `Sec.`, `Ch.`, `Fig.`), read only when the line after is a marker.
- Duplication check: the other full-stop rule in the crate, `opens_item`'s own initial rule (an upper case letter before a full stop is a name), is about the next line's marker, not the line before; the two do not overlap.

Root-Cause Review:
- Symptom: the last line of a paragraph, the lone number `2.` at the margin, broke off as a paragraph of its own after a full line that ends `... in Action No.`.
- Reproduction: synthesis.rs `a_line_led_by_an_item_marker_opens_a_paragraph`, the `lone` cases: a full line ending in an abbreviation, then a line that is only `2.`.
- Source: crates/ocr/src/synthesis.rs, `opens_item`: `ended` was true for any previous line ending in a full stop, and `2.` is a numeral marker.
- Root cause: a full stop was taken as the end of a sentence or item wherever it stood. A full stop that ends an abbreviation naming the number after it (`No.`, `Nos.`, `Vol.`, `p.`) ends nothing: the number after it is the one it names.
- Evidence: geometry and counts only: a line that reaches the column's right edge (not short) at the page's pitch, then a token of two characters at the same left edge (72 to 81 in a column 72 to 540), one paragraph in the source and two in the reading.
- Scope: any line, whatever its width, ending in one of the listed abbreviations and followed by a line whose first token is a number, bracketed number, or letter marker; a sentence's end (`filed.`) still opens the next item.
- Fix strategy: fix the idea of an ended item at the source: a full stop ends an item unless the word it ends is one of the abbreviations that name a number.
- Regression test: `a_line_led_by_an_item_marker_opens_a_paragraph` (extended): eight abbreviation endings give one paragraph; five real ends (`filed.`, `denied.`, `a motion.`, `; and`, `filed:`) give two.
- Blast radius: a typed list whose item ends in one of those abbreviations (`... see Art.`) followed by the next item's number would read as one paragraph; a list item ends in a sentence in practice. Not run here: no Rust build on this Mac.

## The weight of a line reaches the synthesizer: `crates/engine/src/compare.rs` (Piece, read_pieces), `crates/ocr/src/lib.rs` (Word), `crates/ocr/src/synthesis.rs` (continues)

Native-Code-First Review:
- Need: the synthesizer told, for a text page, which lines are set wholly in bold, so a bold heading is not joined to the regular text under it by geometry alone.
- Search: crates/engine/src/compare.rs (`Piece`, `rows_of`, `read_pieces`, `native_blocks`, `weight_and_slant`: the page's blocks already carry the weight, as `TextBlock::bold` and the font's name), crates/edit/src/text.rs:90 (`TextBlock::bold`), crates/ocr/src/synthesis.rs (`Placed::of`, `continues`, and `synthesize_with_lines`, which gathers the flowing lines of consecutive text regions into one run), crates/ocr/src/lib.rs (`Word`, whose only struct literal is `Word::new`; `merge.rs` and `engine/src/ocr.rs` copy a word with `..` and so keep the new field), crates/ocr/Cargo.toml (no new dependency).
- Native option: the weight is read where it is already known (the block) and carried on `Piece`, as its spacing flags are; the line's weight is read in `Placed::of` beside the box it already measures.
- Gap: `Word` has no face, so nothing between the block and `continues` could say a line was bold. Ending a region at the change was considered and does not work: synthesis gathers the lines of consecutive text regions into one run (`pending`) before grouping, so a region boundary is no paragraph boundary.
- Decision: extend at the narrowest boundary that reaches the grouping: one `bool` on `Word` (default `false`, set by a builder), set by `read_pieces` from the piece; read once in `Placed::of`; one rule in `continues`.
- Duplication check: `Paragraph::bold` and `Block::bold` are outputs of the kind (a heading is bold); this is an input from the page's face. Nothing else in the crate reads a face.

Root-Cause Review:
- Symptom: on text pages, a bold point heading of one line running nearly to the right margin was joined to the regular body paragraph under it (three times in one memo, including a bold heading of two lines and an all-capitals bold heading ending in typed underscores): one Word paragraph, written in one weight.
- Reproduction: engine tests.rs `a_bold_heading_and_the_regular_text_under_it_are_two_paragraphs` and `a_bold_lead_in_on_the_first_line_is_one_paragraph`; synthesis.rs `a_paragraph_does_not_change_from_wholly_bold_to_regular`.
- Source: crates/engine/src/compare.rs, `read_pieces` / `Piece`: the words handed to `synthesize_with_lines` are built from the pieces' text and boxes only; the weight the page's blocks know (`TextBlock::bold`, the font's name) is dropped there.
- Root cause: the evidence that tells a heading from the text it heads was lost before the grouping. By geometry alone the lines are one paragraph: the heading is not short (90 to 531 in a column about 72 to 540), the body's first line is at the page's pitch (27 points) and starts 18 points to its right, under the paragraph indent of 1.5 line heights, with no marker and no hang. A paragraph does not change from a wholly bold line to a wholly regular one at a line break, and the synthesizer had no way to see it.
- Evidence: geometry and counts only, as above; the block's own weight is bold for the heading's lines and regular for the body's, in every one of the three cases.
- Scope: text pages (blocks with a face); a recognised page has no face and keeps today's grouping (`bold` false throughout, so the rule never fires). Any bold line followed by a line with no bold word, whatever the spacing, the indent or the heading's length.
- Fix strategy: carry the weight to the grouping: `Piece` and `Word` hold it, `Placed` reads it per line (a word with no letter or digit, such as a typed rule, says nothing), and `continues` does not continue a paragraph from a wholly bold line to a line with no bold word. A bold lead-in followed by regular words on the same line is not wholly bold; a heading of two bold lines continues as before.
- Regression test: the three tests above: a one-line bold heading over regular text at a small indent and at the page's pitch is two paragraphs, as is a two-line bold heading; the same lines without weight are one; a bold phrase then regular words on one line and a regular second line is one paragraph; a typed rule after a bold heading takes no weight.
- Blast radius: text pages whose bold line is followed by a regular line within one paragraph: a bold phrase that fills a whole line of a paragraph (rare) now breaks there. A line of regular text followed by a wholly bold line is not touched. Not run here: no Rust build on this Mac.

## A wrapped line ends no item: `crates/ocr/src/synthesis.rs` (opens_item)

Native-Code-First Review:
- Need: to know whether the line before a marker was broken by the writer or wrapped at the column's edge, on text pages and recognised pages alike.
- Search: crates/edit/src/text_regions/grouping.rs:467 (`break_gap`: an unmarked row that reaches the paragraph's right edge, within slack of the font size, is a wrap), crates/ocr/src/synthesis.rs (`opens_item`, `Frame::right`, `Frame::short`, `column_edge`, `EDGE_SHARE`), crates/engine/src/compare.rs (`read_pieces`, `rows_of`: on a text page the synthesizer's `Word`s are whole rows, so no per-word width exists there), crates/ocr/Cargo.toml (no new dependency).
- Native option: `break_gap`'s rule, in the synthesizer's own terms: the tolerance the page's column edges use (`EDGE_SHARE` of the body's line height) against `Frame::right`; no new field, constant or measure.
- Gap: `Frame::short` (0.75 of the column) cannot tell a wrapped line from an item that ends at 90 percent of the width; the old `opens_item` did not look at where the line ended at all.
- Decision: reuse: one condition in `opens_item`, which now takes the two lines and the frame. An earlier version measured the next line's first word and the line's word space; that needs real word boxes and fails on text pages, where a `Word` is a row, and is dropped.
- Duplication check: not a second short-line rule: `short` decides whether a line ends its paragraph by its length, this whether a marker after a line can open an item; the edge test is `column_edge`'s tolerance and `break_gap`'s rule.

Root-Cause Review:
- Symptom: a paragraph that sets out two numbered requirements broke at the second one: the line before ends in a semicolon and runs to the column's right edge, and the next line, at the margin, opens with a bracketed number. The original is one paragraph.
- Reproduction: synthesis.rs `a_marker_after_a_wrapped_line_is_the_sentence_going_on`: a first line indented, a second line that runs to the right edge ending in `;`, `; and`, `:` or a full stop, then a line opening with a bracketed number, a lower case letter or a lone `2.`; the same with the second line stopping 60 short of the edge.
- Source: crates/ocr/src/synthesis.rs, `opens_item`: whether the item before ended was judged from the last characters of its text alone.
- Root cause: a line ends its item only where the writer broke it. A line that runs to the column's right edge wrapped: its last character is where the text happened to fall, and the marker after it is the sentence going on. The old test took a closing character for the end of the item and ignored where the line stopped; `short` is the wrong measure, since an item can end at 90 percent and a wrapped line is at the edge.
- Evidence: geometry only: the line before spans 108 to 540 in a column 72 to 540 and ends in `;`, so its right edge is the column's; an item that the writer ended there would stand short of it by more than the edge tolerance (half a body line height).
- Scope: any marker line (bracketed number or letter, `3)`, lone `2.`, lower case `b.`) after a line ending in `;`, `:`, a sentence's full stop, `and` or `or` that stands at the column's right edge; bullets are untouched; items that stop short of the edge still open an item. The measure is a position, so it holds for text rows and recognised words alike.
- Fix strategy: require that the line before did not stand at the column's right edge, within `EDGE_SHARE` of the body's line height, the rule `break_gap` applies in the edit crate.
- Regression test: the test above (to the edge: 0 short against a tolerance of 6; partway: 60 short, and past `SHORT_LINE`, so `opens_item` is reached), and `a_line_led_by_an_item_marker_opens_a_paragraph`, whose fixtures now sit under two lines that set the column's edge wider than the item lines (the old item lines stood at the edge, which is a wrap under this rule; their assertions are unchanged).
- Blast radius: a list whose item lines are justified to the right edge and end in `;` reads as one paragraph where its marker is not decimal with text (`2. text` is still its own paragraph by role). Known limit: a ragged-right paragraph whose wrapped line ends more than the tolerance short of the edge still opens an item at a marker after `;`, as before this change. Not run here: no Rust build on this Mac.

## The next marker of the list a paragraph opened ends an item at the edge: `crates/ocr/src/synthesis.rs` (opens_item, follows_marker)

Native-Code-First Review:
- Need: to tell an item that fills or overruns its last line from a sentence that wrapped, when both stand at the column's right edge.
- Search: crates/ocr/src/synthesis.rs (`opens_item`, `continues`, which already holds the paragraph's first line, `marker_token`, `is_roman_number`, `to_roman`, `marker_led`), crates/edit/src/text_regions/grouping.rs:467 (`break_gap`, whose edge rule `opens_item` already follows), crates/ocr/Cargo.toml (no new dependency).
- Native option: `marker_token` reads both markers, `to_roman` gives the numeral's value by the same table `is_roman_number` searches; `continues` passes `first` as it does to `returns_to_hang`.
- Gap: nothing says one marker is the successor of another; the position of a line cannot say whether the writer ended it at the edge.
- Decision: extend: one small function beside `opens_item` that compares two markers by style and next value, and a fourth argument to `opens_item`; no second marker parser.
- Duplication check: `is_item_marker` and `marker_led` ask whether text is a marker; this asks whether one marker follows another.

Root-Cause Review:
- Symptom: after the edge rule, one item of a relief list in a text PDF merged with the next: a single-line item ending in a semicolon, whose text ran to 550 in a column ending at 540 (that list has its own right indent), followed by the line opening with the next marker; the neighbours end more than the edge tolerance short and still split.
- Reproduction: synthesis.rs `the_next_marker_after_an_item_at_the_edge_opens_an_item`: single-line items, one of which runs to the column's edge or 4 past it, then a line opening with the next marker (`(c)`, `(iv)`, `2.`, `3)`, `b.`), the same with a marker that is not the successor, and with a paragraph that opened with ordinary words.
- Source: crates/ocr/src/synthesis.rs, `opens_item`: the edge rule treated every line at the column's right edge as wrapped.
- Root cause: standing at the edge shows that the writer could not have ended the line sooner, not that they did not end it there: an item that fills or overruns its last line stands at the edge as a wrapped line does, so geometry alone cannot tell them apart. The page gives the missing evidence: the paragraph opened with a marker, and the next line opens with the marker that follows it, so the writer is setting the next member of the list the paragraph opened.
- Evidence: geometry and markers only: marker at 180, text at 212, the item's right edge at 550 against a column edge of 540; the lines before and after it end at 396, 469, 532 and 477.
- Scope: any marker line after a line at the edge ending `;`, `:`, a sentence's full stop, `and` or `or`, in a paragraph that opened with a marker of the same style whose successor it is; every other marker after a line at the edge is still the sentence going on.
- Fix strategy: pass the paragraph's first line to `opens_item`, and let a wrapped line still end an item when the next line's marker is the successor of the first line's (same style; next number, next letter of the same case, or next roman numeral; `(i)` counts as a successor on either reading).
- Regression test: the test above (to the edge and 4 past; successors `(c)`→`(d)`, `(iv)`→`(v)`, `2.`→`3.`, `3)`→`4)`, `b.`→`c.`; non-successors; a paragraph of ordinary words), and `a_marker_after_a_wrapped_line_is_the_sentence_going_on`, whose first line is ordinary words.
- Blast radius: a sentence that opens with a marker and wraps at the edge, followed by the next marker with its own paragraph (`(a)` then `(b)` set as separate items that wrap) is split as it was before; a wrapped sentence inside a list whose next line is a bracketed `(i)` after `(h)` splits as an item, which it is. Not run here: no Rust build on this Mac.

## A heading keeps one case style across a line break: `crates/ocr/src/synthesis.rs` (continues, capitals_line)

Native-Code-First Review:
- Need: to tell a wrapped heading from a heading and the subtitle under it.
- Search: crates/ocr/src/synthesis.rs (`continues`, `role_of`, `heading_shaped`, `title_shaped`, `capitals_word`, and the bold rule at the head of `continues`, which keeps a paragraph's weight across a break), crates/ocr/Cargo.toml (no new dependency).
- Native option: the bold rule's idea (a paragraph does not change its typeface at a line break) applied to case; `heading_shaped` already tests for all capitals, but asks for two words.
- Gap: the roles do not carry the case style: a heading set in the body's size is a `Label` whether it is capitals (`heading_shaped`) or title case (`title_shaped`), so comparing roles cannot see it.
- Decision: extend: one small function, `capitals_line` (every letter upper case, at least one), compared across the line break in the one arm that joins heading lines.
- Duplication check: `capitals_word` asks for one word and `heading_shaped` for two or more; this asks the case of a line of any length, and replaces nothing.

Root-Cause Review:
- Symptom: a centred heading line and the shorter centred line under it, a bracketed phrase in mixed case, were read as one heading, five times in one paper, where the original has two paragraphs.
- Reproduction: synthesis.rs `a_heading_changing_case_style_at_a_line_break_is_two_headings`: a line of capitals then a bracketed line in mixed case makes two headings; two lines of capitals make one; two title case lines of different lengths make one.
- Source: crates/ocr/src/synthesis.rs, `continues`, the (`Heading`|`Label`, `Heading`|`Label`) arm: it joined two such lines on font agreement and closeness alone.
- Root cause: the arm never asked whether the second line is the first one's wrap. A heading keeps one case style across a line break, as a paragraph keeps its weight; a change from capitals to mixed case is a heading and its subtitle. Nothing compared the two lines' case.
- Evidence: geometry and case only: first lines 228, 242, 232 and 250 wide in a column 468 wide, set wholly in capitals, each with a centred line under it in mixed case (three at most 100 wide, one 268 wide, wider than its first); the memo's three-line title is wholly capitals in all three lines.
- Scope: every pair of heading-shaped or title-shaped lines where one is wholly in capitals and the other is not; a lone capitals word after a heading is another arm and unchanged.
- Fix strategy: require the two lines to share a case style, with the arm's other conditions kept.
- Width measure tried and dropped: a first version required the earlier line to fill `SHORT_LINE` of the column, as a body line must to have wrapped. A centred heading is often set with indents of its own, so it wraps at its own measure, not the page column: a wrapped indented heading and two short headings look alike by width, and the measure split a two-line title in title case that is set in from the margins (`a_block_set_in_from_the_margins_is_not_a_run_of_centred_titles`).
- Regression test: the test above; `a_block_set_in_from_the_margins_is_not_a_run_of_centred_titles` keeps its two-line title in title case as one heading.
- Blast radius: a heading whose second line differs in case from its first (a capitals heading wrapping into a title-case word, or the reverse) reads as two headings. Not run here: no Rust build on this Mac.

## A heading never begins on the line a wrapped line runs into: `crates/ocr/src/synthesis.rs` (continues, wrapped_into)

Native-Code-First Review:
- Need: inside a paragraph of body text, a line of capitals that a wrapped line runs into goes on with the paragraph, whatever the capitals' shape.
- Search: crates/ocr/src/synthesis.rs (`continues`, `role_of`, `heading_shaped`, `Frame::short`, `close`, `font_agrees`, `EDGE_SHARE`), crates/ocr/src/page_layout.rs (`is_caption_line`), crates/ocr/Cargo.toml (no new dependency).
- Native option: every test the rule needs exists (`short`, `close`, `font_agrees`, the edge tolerance); `heading_shaped` is left as it is.
- Gap: no function says a line wrapped into the next; the Plain arm and the heading arms each judge by role alone.
- Decision: extend `continues` with one early rule and one small function (`wrapped_into`) that names the wrap test once; `ends_sentence` names the closing marks.
- Duplication check: the rule is stated once, for both directions (a wrapped line into capitals, capitals into the body line after them); the heading arms below it are unchanged.

Root-Cause Review:
- Symptom: a party name set in capitals over three lines, with a lowercase abbreviation in the first and the last, was cut between the first and second line (the captions of two papers).
- Reproduction: synthesis.rs `a_line_of_capitals_that_a_wrapped_line_runs_into_is_no_heading`: three lines at one left edge, one pitch apart, the first two filling the column, the middle one all capitals; and a capitals line after a short last line.
- Source: crates/ocr/src/synthesis.rs, `role_of` and `continues`: the middle line is a heading by its own shape (`heading_shaped`: all capitals, two words or more), and `continues` has no arm that takes a heading after a body line.
- Root cause: a line was judged a heading from itself alone. A heading is set apart from the text before it; the line a wrapped line runs into is not set apart, so its capitals are the text's typeface (a name, a caption) and not a heading.
- Evidence: geometry only: three lines at 72..322, 72..329 and 72..331, one pitch apart, the same height; the first is under no sentence mark; the page measured one paragraph.
- Scope: a paragraph whose first line is body text or a numbered item, whose line before the capitals line is not short, ends no sentence, is close, in the same font height and at the same left edge; a bold line is left to the weight rule; a heading after a paragraph's short or sentence-ending last line opens its own paragraph as before.
- Fix strategy: in `continues`, where the wrap is known, a line that wrapped into a heading-shaped line, or out of one, continues the paragraph.
- Regression test: the test above.
- Blast radius: a capitals heading that directly follows a full, unpunctuated body line of the same height at the same edge is read as part of the paragraph. Not settled: the caption's lines are judged against the page's column (`Frame::short`), so a caption cell narrower than 0.75 of the page's column reads as short; I could not tell from the report whether the frame there is the cell. Also not settled: how lines 2 and 3 joined in the measured output, since the old arm for a heading then a body line takes only a lone capitals word; the new rule covers that direction as well. Not run here: no Rust build on this Mac.

## A label and its text hang like a marker and its text: `crates/ocr/src/synthesis.rs` (opens_paragraph, label_led)

Native-Code-First Review:
- Need: a line opening with a label and a colon, then its text, treated as an item marker is: its wrapped lines at the text's edge are its own.
- Search: crates/ocr/src/synthesis.rs (`opens_paragraph`, `marker_token`, `marker_led`, `is_item_marker`, `returns_to_hang`), crates/ocr/Cargo.toml (no new dependency).
- Native option: `opens_paragraph` already exempts marker-led lines through one boolean; the label joins that boolean.
- Gap: `marker_token` strips a closing `.` or `)` only, so a word ending in a colon is no marker.
- Decision: extend: one small private function, `label_led`, by shape (one word of letters ending in a colon, with text after it on the line), read where `led_by_marker` is.
- Duplication check: `marker_led` asks for a marker of one to four characters; this asks for a label of letters and a colon; no overlap, and no list of words.

Root-Cause Review:
- Symptom: a letter's reference line, `Re:` at the margin with its text at a tab stop, started a new paragraph at its second line, which stands under the text and not under the label.
- Reproduction: synthesis.rs `a_label_and_its_text_hang_like_a_marker`: a label at the margin, its text 36 points to the right, a wrapped line and a last line at the text's edge: one paragraph; the same indent with no label: unchanged.
- Source: crates/ocr/src/synthesis.rs, `opens_paragraph`: a line 1.5 line heights or more to the right of the line before opens a paragraph, except where the line before is marker-led.
- Root cause: the hang of a label was read as a first-line indent. A label and its text at a tab stop have exactly a marker's layout (the wrapped lines stand at the text), but only a marker was exempt.
- Evidence: geometry only: the label at 151..169, its text from 187 to 533 on the same baseline, the wrapped line at 187..530.
- Scope: any line opening with one word of letters ending in a colon and more text on the line (`Re:`, `cc:`, `To:`, `From:`), whether a text page gives the label and the text as two pieces or one row; the text's own position is not read (no word boxes exist for a text row).
- Fix strategy: count such a line as led the same way as a marker-led one.
- Regression test: the test above.
- Blast radius: a paragraph whose first line opens with a one-word colon label (`Note: ...`) and whose next line stands 1.5 line heights or more to the right of it no longer opens a paragraph. Not run here: no Rust build on this Mac.

## A line left of an item's marker, off the margin, is not the item's: `crates/ocr/src/synthesis.rs` (continues, left_of_item)

Native-Code-First Review:
- Need: a line that stands left of the marker the paragraph opened with taken for the item's wrap, where the item was a single line.
- Search: crates/ocr/src/synthesis.rs (`returns_to_hang`, `continues`, `opens_paragraph`, `marker_led`, `Role::Numbered`, `Frame::left`, `EDGE_SHARE`), crates/engine/src/tests.rs (`a_paragraph_the_page_cut_into_text_objects_is_one_word_paragraph`: a numbered paragraph whose marker is at a first-line indent and whose wrapped lines return to the margin), crates/ocr/Cargo.toml (no new dependency).
- Native option: `marker_led`, `Role::Numbered`, the column's left edge and the edge tolerance, as `opens_paragraph` and `returns_to_hang` already use them.
- Gap: `returns_to_hang` needs a wrapped line at the text's edge, which a single-line item does not have, and nothing says where a marker-led paragraph's lines can stand.
- Decision: extend: one small function, `left_of_item`, a condition in the (`Plain`|`Numbered`, `Plain`) arm.
- Duplication check: `returns_to_hang` is the other half of the same fact (a hang ends where a line comes back to the marker); this is for the line that stands left of it.

Root-Cause Review:
- Symptom: after a list item set on a single line (`d. ...`, 144..512), the next line (from 108), a separate paragraph in the original, was joined to the item.
- Reproduction: synthesis.rs `a_line_left_of_an_items_marker_and_off_the_margin_is_not_the_items`: a single-line item at 72 in from the margin and a line 36 in: two paragraphs; the same with no marker: one; a numbered paragraph with its marker at a first-line indent and wrapped lines at the margin, one ending a sentence 10 short of the edge: one.
- Source: crates/ocr/src/synthesis.rs, `continues`: the (`Plain`, `Plain`) arm took the next line for the item's wrap; 512 is not short, the line is close, and `returns_to_hang` fires only after a wrapped line.
- Root cause: nothing compared a line with the places a marker-led paragraph's lines can stand. They stand at the text's edge (hanging), at the marker's edge, or back at the column's left edge (a paragraph numbered at a first-line indent); a line left of the marker that stands at none of these is not the item's. A first version also required that the line before end a sentence short of the edge; that is no evidence the item ended (sentences end inside paragraphs, and lines fall short of a justified edge), and it split a numbered paragraph at a wrapped line that ended a sentence 10 short of the edge (past the tolerance of 6). It is dropped.
- Evidence: geometry only: item at 144..512, next line from 108; the column's left edge is 72, so 108 is the margin, the marker and the text's edge of no line.
- Scope: a paragraph whose first line is marker-led (`Role::Numbered` or `marker_led`) and a following line more than the edge tolerance left of the marker and more than the edge tolerance from the column's left edge.
- Fix strategy: in `continues`, refuse a line left of the paragraph's marker that is not at the column's left edge.
- Regression test: the test above; the engine numbered-paragraph test keeps passing (its wrapped lines are at the margin).
- Blast radius: a paragraph with a marker whose wrapped lines stand at an indent of their own left of the marker and off the margin splits there (a block indented differently from its marker), which the page sets as another paragraph. Not run here: no Rust build on this Mac.

## Space left between lines sets them a paragraph apart: `crates/ocr/src/synthesis.rs` (close, mark_blank_lines)

Native-Code-First Review:
- Need: to see, from the lines around a step, that space was left between two lines (a blank line, space after a paragraph), even where the boxes' gap is under `LINE_GAP` line heights.
- Search: crates/ocr/src/synthesis.rs (`close`, `Frame::of` where `pitch` is set, `PITCH_SHARE`, `LINE_GAP`, `median`, `mark_shared_edges`, which marks lines over the gathered `pending` list in the same way), crates/ocr/src/page_layout.rs (`same_block`, `BLOCK_GAP`: a block gap in line heights, the same box-gap measure), crates/ocr/Cargo.toml (no new dependency).
- Native option: `PITCH_SHARE` as the share a step may exceed the line spacing by; `close`'s own middle-to-middle measure of where a line stands; the marking pass the shared-edge flag already uses.
- Gap: `Frame::pitch` is one number per page, the lower quartile of the steps between neighbouring lines of the flowing regions (`Frame::of`), and `close` accepts a gap under `LINE_GAP` × height or a step within `PITCH_SHARE` × pitch, whichever is the more generous. A page that mixes single-spaced blocks with double-spaced text has no one pitch, and the box-gap clause never sees space after a paragraph.
- Decision: extend: one `bool` on `Placed` (`blank_above`) set by one small function over the gathered lines, read by `close` as a veto; the page pitch is left as it is.
- Duplication check: `at_pitch` still says a step is a line spacing; this says the step is more than the lines around it stand apart. The page pitch is not consulted.

Root-Cause Review:
- Symptom: a court's name set one paragraph above a party name in capitals (a gap of 12.5 between boxes 13.3 tall, a step of 25.8 against lines 15.85 apart) was read as one paragraph with it; the same happened to any paragraph set apart by space after it rather than a whole blank line.
- Reproduction: synthesis.rs `space_left_between_lines_is_a_paragraph_apart`: single-spaced lines, 10 of space after the third, make two paragraphs; steady lines at 16 or at 32 make one; a single-spaced block over a double-spaced body makes two, the body one.
- Source: crates/ocr/src/synthesis.rs, `close`: `gap <= LINE_GAP * height || at_pitch`. A text line's box is about 1.15 times its type, so the gap between boxes is small, and a step of 1.6 line spacings has a gap of 12.5, under 1.2 × 13.3 = 16.
- Root cause: `close` compared a gap against the box's own height, which says nothing of how much space was left, and nothing compared the step with the spacing of the lines around it. The page's one pitch is no reference for it: how `Frame::pitch` is measured (the lower quartile of all steps) makes it the tightest spacing that makes up a quarter of the page's steps, so on a page that mixes single-spaced blocks with double-spaced text it is the single spacing, and a step compared with it would split every double-spaced line. The reference is local.
- Evidence: geometry only: court line 72..342 ending at 85.3, name line from 97.8, boxes 13.3 tall, name lines 15.85 apart: step 25.8, 1.63 times the lines' own spacing, over `PITCH_SHARE` (1.4); the blank line (a gap under 16) was taken as a line spacing.
- Scope: any two lines whose step exceeds `PITCH_SHARE` times the mean of the steps beside it; a step with no neighbouring step to compare with, and two rows on one baseline, are not marked; steady lines at any pitch (double spacing included) are never marked. Scans: a recognised line's box is as tall as its tallest word, so middles jitter; a step is marked only against 1.4 times the mean of its two neighbours, so a jitter under 40 percent does not mark one. This is not measured here.
- Fix strategy: mark such lines (`mark_blank_lines`, middle to middle, the lines on either side) and let `close` refuse them.
- Regression test: the test above; existing fixtures at 12-point boxes and an 18-point pitch have steady steps or a step of two pitches between paragraphs, which a veto agrees with, so none is edited.
- Blast radius: every page whose lines are set a paragraph apart by space less than a blank line now reads them as two paragraphs; a single-spaced block directly above a double-spaced body is two paragraphs where the step was within `PITCH_SHARE` of the page's double pitch and read as one. A paragraph of single-line paragraphs set apart by equal space has no step to compare and reads as before. Not run here: no Rust build on this Mac.

## A line is short of the column it is set in, which the text beside it bounds: `crates/ocr/src/synthesis.rs` (mark_columns, Frame::short)

Native-Code-First Review:
- Need: an edge for the column a table cell's lines are set in, so a name wrapped at the cell's edge is not short of the page's column.
- Search: crates/ocr/src/synthesis.rs (`Frame::of`, `Frame::short`, `column_edge`, `shared_edge`, `at_right_edge`, `close`, `mark_blank_lines`, `mark_shared_edges`), crates/ocr/src/page_layout.rs (`same_block`, `COLUMN_OVERLAP`: the horizontal overlap that makes lines one column and not two blocks side by side), crates/engine/src/compare.rs (`read_pieces`: the gutter rule takes a gap for a gutter only where the neighbouring rows keep it clear, and consecutive lines of one kind are merged into one region, so a cell's own block is not kept for the synthesizer), crates/ocr/Cargo.toml (no new dependency).
- Native option: the stacking rules the page's lines already follow (`PITCH_SHARE`, `COLUMN_OVERLAP`, the pitch and the line-spacing gap `close` uses); `shared_edge` for the stack's left; the edge tolerance; the gutter rule's idea of a column, bounded by what stands beside it.
- Gap: the synthesizer knows one column, the page's (`Frame`); page layout's blocks are lost by the time lines are grouped, are not columns on a double-spaced page (every line is a block), and flowing regions are merged on purpose.
- Decision: extend: one marking pass over the gathered lines (`mark_columns`), one optional pair of edges on `Placed`, and the two places that measure a line against the right edge (`Frame::short`, `at_right_edge`) read it, with one rule and the line's own column as the reference.
- Duplication check: the stack is found by the spacing and overlap rules the page's lines are, not a second block finder, and `Frame::short` keeps its one formula, applied to a different column.

Root-Cause Review:
- Symptom: in a caption's left cell, a party's name set in capitals with a lowercase word on some lines, wrapped at the cell's edge, came out as one paragraph per line, and, where every line was capitals, joined to the court line above it.
- Reproduction: synthesis.rs `a_cells_wrapped_name_is_one_paragraph`: a court line, space, a four-line name in a cell, "Plaintiff,", an index line beside the first name line, and the page's body: five paragraphs, the name one, whether or not its lines share a right edge; the same lines with nothing beside them are a paragraph each; and `an_address_block_alone_stays_one_paragraph_a_line`.
- Source: crates/ocr/src/synthesis.rs, `Frame::short` (and `at_right_edge`, which `opens_item` uses): a line is short when it ends before 0.75 of the page's column.
- Root cause: the underlying invariant was wrong: a line is short of the column it is set in, and the source of the measure was the page's one column. The name's lines end at 322, 329 and 331 in a cell whose text stops where the text beside it begins (364), and the page's column ends at 539, so every line is short of it, and a short line ends its paragraph. The join of the court line was a second cause, fixed by the blank-line rule (`close`).
- Evidence: geometry only: the cell's name lines end at 322, 329 and 331 from a left edge of 72, the text of the right cell stands on the same rows from 364, the court line 72 to 342 above them with 12.5 between the boxes, and the page's body 72 to 539; in the invented cell the lines end at 294, 275, 259 and 258 with the index line at 311.
- Scope: the class of stacks of two lines or more at the page's line spacing, overlapping horizontally, with text beside them (a line not in the stack that shares rows with it and starts at or past its rightmost line): the stack's column runs from its shared lowest left edge, else its leftmost line, to the nearest such line's left; each line is short when it ends before 0.75 of that column's width. A line alone, and a stack with nothing beside it (an address block, a body paragraph, a signature block), are open page up to the page's column and judged against it as before; a body paragraph's own stack has nothing beside it.
- Fix strategy: repair the source of the measure, working outward from the invariant: bound a stack's column by the text set beside it, give each line its column, let `Frame::short` apply its one formula to it, and let the wrap test (`at_right_edge`) measure the edge tolerance from the column's right edge.
- Width measure tried and dropped: a first version took the column's right edge from the stack's own lines, the outermost right edge two of them share. A line's own right edge cannot say where its column ends: two ragged lines that happen to end together (an inside address, a sender's block, a signature block) made a narrow column that every line cleared at 0.75, and the lines of those blocks joined; and a cell whose lines share no edge was missed. The cell's column is bounded by what stands beside it, which an address block does not have.
- Regression test: the tests above (name joined with a cell beside it, with and without a shared edge; each line a paragraph with no cell; an address block alone of five lines stays five paragraphs).
- Blast radius: a stack with text beside it on the same rows whose lines are short of the page's column but past 0.75 of the gap to that text now has no short line, so lines that were each a paragraph join where nothing else ends them (a short block beside a column of text, such as a signature set against a seal); the wrap test measures from the gap's edge, so a wrapped line in a cell is not taken for one at the edge (it opens items as it did). Not run here: no Rust build on this Mac.

## A caption's lines are grouped by the rules body text is: `crates/ocr/src/synthesis.rs` (add_region, caption_lines, mark_page_lines)

Native-Code-First Review:
- Need: a party's name wrapped in its caption cell judged by the same rules as wrapped body text, against its cell's own column.
- Search: crates/ocr/src/synthesis.rs (`synthesize_with_lines`, `Builder::add_region`, `Builder::flowing`, `continues`, `mark_columns`, `mark_blank_lines`, `block_kind`), crates/engine/src/compare.rs (`read_pieces` and `caption_columns` mark the lines of a caption's two cells; `native_blocks` cuts a text block's rows into one group per synthesized paragraph, and keeps a whole block as one group only where its first row is a caption column line), crates/ocr/src/page_layout.rs (`is_caption`, `caption_columns`), crates/ocr/Cargo.toml (no new dependency).
- Native option: `continues` with its frame, the column marks of `mark_columns`, and `flowing`'s run-and-push loop, all reused as they are.
- Gap: a caption block's lines never reach `continues`: `add_region` makes each a paragraph, so a wrapped name can only be one paragraph where the PDF's own text block already held its rows (the cell's title, in one block); and the column marks were made over the flowing lines only, so the lines of the block beside a cell could not bound it.
- Decision: extend: `caption_lines` groups a caption block's lines with `continues`, the columns and caption blank lines are marked over every line of the page in reading order (`mark_page_lines`), and the other block kinds are unchanged.
- Duplication check: no second grouping rule: `caption_lines` calls `continues`; the only difference is where the run starts, since a line that opens with capitals (a court, a district) stays a paragraph of its own.

Root-Cause Review:
- Symptom: a caption's party names wrapped in the left cell came out as a paragraph per line (a name of three lines, a defendant of five), where the same name outside a caption block, and the cell's title beside it, read as one paragraph each.
- Reproduction: synthesis.rs `a_caption_cells_wrapped_name_is_one_paragraph`: a caption block of two lines of capitals, a name wrapped over three lines (mixed case, the last in capitals), and a line set right, with a block of cell lines beside the name and the page's body; the name is one paragraph, the two lines of capitals and the line at the right each their own; with nothing beside the name its lines are each a paragraph. Read with the installed builds, the variants with the same lines and no right cell, and with no party words (a court's name and a county still make the block a caption), split alike.
- Source: crates/ocr/src/synthesis.rs, `Builder::add_region`: every line of a block region is a paragraph of its own, and a caption block is a block region.
- Root cause: the underlying invariant, that lines which wrap are one paragraph, was applied to flowing text and not to caption blocks, so no frame and no rule judged a caption cell's lines; the wrapped name survived only where the PDF's own text block held its rows. The measure a cell's lines are short of is the cell's, which the marks of `mark_columns` give (the text beside it), but those were made over the flowing lines only.
- Evidence: geometry only: name lines 78..258, 270 and 174 in a left cell whose text beside it starts at 311; a title in the right cell of five lines in one text block read as one paragraph; the same name with no caption block (one court line, a blank line) read as one paragraph; the variants without a right cell or party words split the same, so the cause is the block kind, not the cell.
- Scope: the class of caption and caption-column blocks: a run that opens with plain text or a numbered item goes on while `continues` says the next line wraps into it, against its cell's column where text stands beside it and the page's otherwise; a run that opens with capitals, a line with a blank line before it, and a line not close or not at the same left edge are each a paragraph. Caption lines of the other kind (header, footer, signature, exhibit) are unchanged. Not covered: a name in a cell with nothing beside it on its rows (a defendant below the title) is judged against the page's column, as an address is.
- Fix strategy: repair the source: let `continues` group a caption block's lines as it does flowing lines, mark the columns and the caption lines' blank lines over the page's whole run of lines so the block beside a cell bounds it, and keep a line that opens with capitals a paragraph of its own.
- Regression test: the test above, the existing caption tests (every line of the fixture caption is still a paragraph of its own: capitals lines open their own runs and the other lines are short of the page's column), and `legal_lines_become_lists_headings_and_blocks`.
- Blast radius: a caption whose plain-text lines wrap into each other against the cell's column now join (the name); a caption of short plain lines (a county, a defendant's role) that are not short of the cell's column but close to it could join. Also this commit reverts the widening of the paragraph a line of capitals may open (a sender's name joined to the address under it in a signature block): `continues` takes a paragraph that opens with capitals for a heading again. Not run here: no Rust build on this Mac.

## The rows of a wrapped paragraph are one paragraph in a caption cell: `crates/export/src/layout.rs` (caption_lines)

Root-Cause Review:
- Symptom: a defendant's name wrapped over three rows in a caption's left cell was cut after its first row: the first row stood as one paragraph of the cell and the second and third, which the page's text blocks held together, as another. A superscript or italic run at the end of the first row made the cut, and a name set in one style did not show it.
- Reproduction: export tests.rs `the_rows_of_a_wrapped_caption_paragraph_are_one_paragraph_in_its_cell` (four blocks of one reader paragraph on four rows, then another paragraph, beside a right cell); and invented captions read with the installed build, where the same name with its first row in italics, or ending in a superscript, was cut after the first row and, with its first row in the style of the rest, was not.
- Source: crates/export/src/layout.rs, `caption_lines`: a cell's blocks are joined into one paragraph only when they have one `order` and stand on one row.
- Root cause: the invariant that rows which wrap are one paragraph was held by the reader's grouping (the synthesizer now gives a wrapped name one paragraph, and the engine gives its blocks one paragraph number) and dropped at the table: the cell's paragraphs were rebuilt from the blocks' rows, so a paragraph reached the cell whole only where the page's own text block already held all its rows. A text PDF cuts a block wherever the style changes, so a row ending in a superscript was a block of its own, and the rows after it another.
- Evidence: geometry and structure only: the name's three rows are one reader paragraph; the blocks are the first row and its trailing run (one row, joined), then a block of the second and third rows; the cell had them as two paragraphs.
- Scope: the class of caption cells whose blocks carry one reader paragraph on more than one row: those rows are joined into one paragraph, a hyphen at the end of a row is dropped as the engine's `link_runs` does; blocks with no paragraph number, or with different numbers, are as before one paragraph per row.
- Fix strategy: keep the invariant where the cell is built: join the rows of one reader paragraph, found by its paragraph number, as the writer already joins them outside a table.
- Regression test: the export test above, and `a_text_pages_caption_runs_make_one_paragraph_per_row` (its blocks carry no paragraph number), `scanned_caption_lines_with_overlapping_boxes_stay_separate_lines` and `a_caption_in_two_columns_is_a_one_row_table_in_its_place`, which keep a paragraph per row.
- Blast radius: a caption cell whose reader paragraph spans rows is one paragraph: a name (the point), but also any lines the synthesizer joins there. Not run here: no Rust build on this Mac.

## A line goes left of the line before it only as a return from an indent: `crates/ocr/src/synthesis.rs` (continues, steps_left)

Native-Code-First Review:
- Need: to tell a wrapped line that returns to the margin after a first-line indent from a line that stands left of the line before it for another reason.
- Search: crates/ocr/src/synthesis.rs (`left_of_item`, now `steps_left`, `opens_paragraph`, `PARAGRAPH_INDENT`, `returns_to_hang`, `Placed::at_neighbour_edge`, `Frame::left`, `Placed::column`, `EDGE_SHARE`), crates/engine/src/tests.rs (`numbered_papers`: a number at 108, text at 144, wrapped lines at 72), crates/ocr/Cargo.toml (no new dependency).
- Native option: the left edge the column and the page already give, the edge a line shares with its neighbours (`at_neighbour_edge`, set where `title_shaped` needs it), the edge tolerance, and the first-line indent measure in body heights that `PARAGRAPH_INDENT` is.
- Gap: `PARAGRAPH_INDENT` is the least a line may stand right of the one before it to open a paragraph; nothing bounds how far left a line may go and stay in one.
- Decision: extend `left_of_item` into `steps_left`, the one rule for a line left of the line before it (the item case it had stays), with two bounds in body heights beside `PARAGRAPH_INDENT`.
- Duplication check: no sibling rule: the item test is the same function's first half; the bounds are in heights, as `PARAGRAPH_INDENT` is, so they scale with the page.

Root-Cause Review:
- Symptom: in a caption's cell, a line set right ("Plaintiff,") and the line under it set centred ("-against-"), and a line set right ("Defendant.") and a typed rule of dashes under it running back to the margin, each pair came out as one paragraph.
- Reproduction: synthesis.rs `a_line_left_of_the_line_before_is_a_return_from_an_indent_or_another_paragraph`: a line set right over one set centred, and one over a rule that runs back to the margin, make two paragraphs each; a first-line indent of an inch and of half an inch returning to the margin, and a quotation's indent returning to the edge its other lines share, stay one.
- Source: crates/ocr/src/synthesis.rs, `continues`, the (`Plain`, `Plain`) arm: nothing in it asked how far left of the line before a line stands, so a line left of one that reaches 0.75 of the column was a wrapped line.
- Root cause: the underlying invariant, that a paragraph's lines share one alignment (a left margin with at most a first-line indent above it, or a right edge, or a centre), was held only for a line that goes right. A line goes left of the one before it in a paragraph only as a return from an indent, and the return lands on an edge: a tab stop's distance, or farther to the column's left edge or one the lines after it share.
- Evidence: geometry only: "Plaintiff," at 273..320 over "-against-" at 190..232 (83 points left, 6.2 body heights, and an edge no other line shares); "Defendant." at 293..357 over a rule at 77..370 (216 points left, 16 heights). The bound: a modest return is at most 3.5 heights (about half an inch), any return at most 8 (about an inch and a half) and past 3.5 only to an edge. The 83 point case is 1.8 times the modest bound, so it is decided by the edge, not by the distance: it lands at 190, which is neither the column's left (72) nor an edge the lines after it share, so it is another paragraph; a one inch indent returning to the margin (5.4 to 6 heights) lands on the margin and stays.
- Scope: the class of a line left of the line before it by more than the edge tolerance in a (`Plain`, `Plain`) pair: it continues when the step is modest, or when it is no more than 8 heights and lands at the column's left edge (the column's own where it has one, else the page's) or at an edge its neighbours share; a marker-led paragraph's line left of its marker and off the margin is another, as before. Not covered: a line set right or centred that happens to land within a tab stop of the line before (3.5 heights).
- Fix strategy: put the invariant where lines are grouped: let `steps_left`, the one rule for a line left of the line before, take both the item case and the first-line indent case, instead of a rule that names the failed pair.
- Regression test: the test above, `a_line_left_of_an_items_marker_and_off_the_margin_is_not_the_items` (the item case, unchanged) and the engine's numbered-paragraph tests, whose wrapped lines return to the margin.
- Blast radius: a paragraph whose first line is indented more than a tab stop and whose wrapped lines return anywhere but the margin or an edge their followers share splits there; a ragged block set with lines further left each time (a signature block set right-aligned by rows) reads as one paragraph a line. Not run here: no Rust build on this Mac.

## Tried and reverted: a line ended where the next word would have fitted (round 11)

- Idea: replace the share-of-the-column test (`frame.short`) with the question a wrap actually answers, whether the next line's first word would have fitted in the room left, estimating that word from the line before's average advance per character.
- Measured on five Word-made papers against the round 10 tip (0 cut paragraphs, 11 joined): 1 cut and 9 joined after three iterations (a stack's shared right edge had to reach the lines; the estimate's error, measured on 450 invented wrapped lines, ran to about one line height and the margin was widened to that).
- Why reverted: the remaining cut (a signature line 26.3 points short, whose next word measured 26.7 points and was estimated at 34.8) is refused by `continues` for a reason the trace could not find, and the net gain (one error) did not justify about 150 lines of estimation and edge-finding whose decisions sit within the estimator's error on real lines. Commits 20aac0101, 318262e7e, a4e2bed64 and 5ec63b23f are reverted; the tree equals bfdeea99c.
- What would make it sound: word boxes on text pages (the edit crate's glyph positions), so the next word's width is measured, not estimated.

## The measured words of a text row: `crates/edit/src/text_regions/grouping.rs` (row_words), `crates/edit/src/text/blocks.rs` (TextBlock::row_words)

Native-Code-First Review:
- Need: the width of the first word of each row of a text page, and the row's own word space, for the reader to ask whether a word would have fitted on the line before.
- Search: crates/edit/src/text.rs:85 (`TextLine::ink`, the boxes of the words a line draws), crates/edit/src/text/interp.rs (where each run's words are cut: at a space glyph, and at a `TJ` jump of more than a fifth of an em either way; a box per word, from its first glyph to its last, with font ascent and descent), crates/edit/src/text/lines.rs (`add_shown` and `text_lines_in` extend a line's `ink` with each run's, `runs()` reads it back), crates/edit/src/text/editor.rs:148 (the only reader of `ink`), crates/engine/src/compare.rs (reads `TextBlock` only, never `ink`), crates/edit/src/text/blocks.rs (`TextBlock::rows` index into the lines `reading_lines` returns, which include the text of form XObjects and set `ink` as page text does).
- Native option: `ink` is already one box per drawn word, so nothing measures glyphs again: the words of a row are read from the boxes of the lines the row holds.
- Gap: `ink` cuts per run, so a word split across runs (a superscript, a change of font inside a word) is two boxes, and `TextLine` never reaches the engine: a `TextBlock` carries only its rows' boxes.
- Decision: extend `TextBlock` with `row_words`, one entry per row as `row_rects` is, filled by one function where the rows are built; boxes that touch with less than a tenth of the size between them are one word. Right-to-left rows get none (the first word read is not the first drawn).
- Duplication check: no second word finder; the cut of words stays `interp`'s, this joins the pieces of one word the runs cut.

Root-Cause Review:
- Symptom: the next-word rule (round 11) had to estimate word widths from a line's average advance, and decided cases inside the estimate's error.
- Reproduction: crates/edit/src/tests.rs `a_blocks_rows_carry_their_first_two_words`.
- Source: crates/edit/src/text/blocks.rs, `TextBlock`: its rows carried boxes and no words, so the reader downstream had no measure of a word.
- Root cause: the underlying fault is that the class of evidence the glyph interpreter measures (each word's box) stopped at `TextLine` and was never handed on with the rows.
- Evidence: `ink` holds a box per word for Word-made text (space glyphs cut words; justified lines are split over `TJ` and `Tj`, which `interp` already handles).
- Scope: the class of every text row of a text page, forms included; a row with right-to-left text or no drawn word has none; rotated text is measured along its baseline.
- Fix strategy: hand the source's measured words on with the row they are of.
- Regression test: `a_blocks_rows_carry_their_first_two_words` (a word split across two runs is one word; the space is the row's own).
- Blast radius: a new field on `TextBlock`; no behaviour changes until something reads it. Not run here: no Rust build on this Mac.

## A row's measured words reach the synthesizer: `crates/ocr/src/lib.rs` (RowMeasure), `crates/engine/src/compare.rs` (Piece, read_pieces), `crates/ocr/src/synthesis.rs` (Placed)

Native-Code-First Review:
- Need: the first word's width and the word space of each line, for the reader's next-word question.
- Search: crates/engine/src/compare.rs (`rows_of`, `read_pieces`: one `Word` per row piece; the gutter and baseline logic is written over row pieces, so rows are not split into words), crates/ocr/src/lib.rs (`Word`, whose only struct literal is `Word::new`), crates/edit/src/text/blocks.rs (`TextBlock::row_words`), crates/ocr/Cargo.toml and crates/engine/Cargo.toml (no new dependency).
- Native option: one optional field on `Word` set by a builder, as `bold` is; `Piece` carries the source boxes beside the row's flags; a recognised word already is one word, so its own box is its width.
- Gap: nothing between the rows' glyph boxes and the synthesizer said how wide a row's first word is.
- Decision: extend: `Word::measure`, `Piece::words`, two fields on `Placed` filled in `Placed::of`; a first word split between pieces (a superscript) is summed, and a row with neither a measure nor single words has no first-word width.
- Duplication check: `Word::rect` is the row's box for a text page; `measure` is the only measure of the word inside it.

Root-Cause Review:
- Symptom: the synthesizer could not ask whether the next line's first word would have fitted on the line before without estimating its width.
- Reproduction: engine tests.rs `a_text_pages_lines_end_where_the_next_word_would_have_fitted` (added with the rule).
- Source: crates/engine/src/compare.rs, `read_pieces`: the word handed to synthesis for a row had the row's box and text and nothing about its words.
- Root cause: the underlying evidence, each word's box, was not carried across the engine's boundary with the synthesizer.
- Evidence: `TextLine::ink` is a box per word; `Word` had only the row's.
- Scope: the class of text-page rows and recognised words; rows with no measure (right-to-left, no drawn word) keep the share test alone.
- Fix strategy: carry the source's measure across the narrowest boundary, `Piece` to `Word` to `Placed`.
- Regression test: the engine test above and the synthesis tests of the fit rule.
- Blast radius: fields only; the reading changes with the rule that follows. Not run here: no Rust build on this Mac.

## A line ended where the next word, measured, would have fitted: `crates/ocr/src/synthesis.rs` (room_for_next_word, ended)

Native-Code-First Review:
- Need: to tell a line the writer ended from one that wrapped, for lines past three quarters of their column.
- Search: crates/ocr/src/synthesis.rs (`Frame::short`, `continues`, `wrapped_into`, `opens_item`, `mark_columns`, `Placed::of`), crates/edit/src/text_regions/grouping.rs:467 (`break_gap`, the same question asked of a block's rows by the share of the measure they fill), crates/edit/src/text/blocks.rs (`TextBlock::row_words`), crates/ocr/Cargo.toml (no new dependency).
- Native option: the reverted rule (commits 20aac0101, 318262e7e, a4e2bed64), its stack edge and its one question shared with `opens_item`, with the estimate replaced by the measured first word and word space that `Placed` now carries.
- Gap: `Frame::short` takes a line past 0.75 of its column for wrapped, which fails for lines that end between 75 and 95 percent of the measure.
- Decision: reuse and extend: restore the rule; `room_for_next_word` compares the room with the measured word and space; no estimate.
- Duplication check: one helper asks the question for the grouping and the item test; `short` still decides where the word has no measure.

Root-Cause Review:
- Symptom: lines of an address, a signature block and a name's last line that stop with room for the next word read as one paragraph; the first version of the rule that asked the question decided lines inside the error of a per-character estimate.
- Reproduction: engine tests.rs `a_text_pages_lines_end_where_the_next_word_would_have_fitted`; synthesis.rs `a_line_ends_where_the_next_word_would_have_fitted` and `a_line_a_word_would_not_have_fitted_on_wrapped_by_the_words_own_width`.
- Source: crates/ocr/src/synthesis.rs, `continues` and `wrapped_into` (the share test alone), and the reverted estimate of the next word's width.
- Root cause: the underlying question is whether the next word would have fitted, and its answer needs the word's width; the source of that width (the glyph boxes) was not carried to the grouping, so it was estimated, with an error that ran to about a line height.
- Evidence: the reverted rule's measurements: 450 wrapped-line pairs, estimate error median 0.2 and largest 11.5 points against a 12.2 point line; the measured width has none.
- Scope: the class of lines in a (`Plain`, `Plain`) pair or a wrapped-into pair; the room is taken to the column the text beside bounds, else the edge three lines of the stack end at, else the page's; a word with no measure leaves the share test alone; a centred heading is not judged. The word space is the line before's own, else a quarter of its height.
- Fix strategy: measure at the source (the word's box) and ask the question with the measure.
- Regression test: unit tests in synthesis.rs and the engine test named above; the earlier tests of the fit rule, whose fixtures' words are real boxes, keep their assertions.
- Blast radius: a text page's lines set short of the edge for a reason other than a writer's break read as a line each where the next word would have fitted (a ragged block set in from the right with fewer than three lines at one edge). The measure is the page's right edge where no other applies, so a page whose outermost shared edge is past its column's (a stray wider pair of lines) gives a block too much room. Not run here: no Rust build on this Mac.

## A line is measured against the nearest edge it shares, the document's included: `crates/engine/src/compare.rs` (document_edges), `crates/ocr/src/synthesis.rs` (synthesize_with_edges, room_for_next_word)

Native-Code-First Review:
- Need: the margin a block is set to on a page whose other lines run past it.
- Search: crates/engine/src/compare.rs (`export_pages_within`, which reads each page's blocks once as it goes; `read_pieces`, the one caller of synthesis), crates/ocr/src/synthesis.rs (`Frame`, `column_edge`, `room_for_next_word`), crates/edit/src/text/blocks.rs (`ReadingBlocks`, `TextBlock::row_rects`), crates/ocr/Cargo.toml (no new dependency).
- Native option: the pages' own rows, already read for export, give the edges; synthesis takes them as one extra list.
- Gap: `Frame` holds one page's edge, the outermost two lines share, which paragraphs with a negative right indent can set past the margin the rest of the document uses.
- Decision: extend: every page is read first (as before, once), the edges pages agree on are passed to synthesis, and `room_for_next_word` takes the nearest edge at or past the line's end.
- Duplication check: the edge test is the fit test's one; no second measure of a column.

Root-Cause Review:
- Symptom: a signature block set to the margin was cut between two wrapped lines, on a page whose body paragraphs end at 558 while the block's own lines end near 540.
- Reproduction: synthesis.rs `a_line_is_measured_against_the_documents_margin_where_its_page_runs_past_it` and compare.rs `a_documents_margin_is_the_edge_its_pages_share`.
- Source: crates/ocr/src/synthesis.rs, `room_for_next_word`: the room was taken to the page's outermost shared edge.
- Root cause: the underlying invariant is that a line is measured against the edge it was set to, and the source of that edge was one page's outermost shared one; a page can mix right indents, and the block's own edge is reached by no three of its lines. The document's pages share the margin.
- Evidence: geometry only: thirteen lines of one page end at 558, the block's lines at 469, 514, 510 and 339, the other pages share 540; after the line at 514 the room is 44 against 558 and 26 against 540, and the next word is 26.7 wide.
- Scope: the class of pages whose own outermost edge lies past the margin the rest of the document shares, or whose blocks have no edge of their own; text pages with visible type (a recognised layer contributes and receives none). Taking the nearest edge at or past the line can only shrink the room, so it errs toward a line that wrapped, as before the fit rule. A single page has only its own edges.
- Fix strategy: supply the source of the measure, the edge the pages share, and take the nearest one.
- Regression test: the two tests above.
- Blast radius: a margin that two pages share by chance (a block two pages set to the same place) is a measure for every page: it can only join. Not run here: no Rust build on this Mac.

## A caption cell's block is cut where a line ended: `crates/engine/src/compare.rs` (native_blocks), `crates/ocr/src/synthesis.rs` (caption_lines, Paragraph::after_line_end)

Native-Code-First Review:
- Need: the caption's cell to be cut where the reader found a line ended, without cutting a title's wrapped lines.
- Search: crates/engine/src/compare.rs (`native_blocks`: a block whose first row is a caption column line is kept as one group), crates/ocr/src/synthesis.rs (`caption_lines`, `room_for_next_word`, `mark_columns`), crates/export/src/layout.rs (`caption_lines`, which joins the blocks of one `paragraph` across rows: only blocks the reader gave one paragraph), crates/ocr/Cargo.toml (no new dependency).
- Native option: the fit test and the column `mark_columns` gives, which the synthesizer already asks of a cell's lines.
- Gap: the synthesizer's paragraphs could not reach a block the engine keeps whole: the engine ignored them for a caption column, and no answer of the synthesizer said which boundaries it was sure of.
- Decision: extend: one `bool` on `Paragraph`, set in `caption_lines` when the line before has a column and the next word would have fitted on it; the engine cuts its whole-block group at those rows.
- Duplication check: one question (`room_for_next_word`), asked by the synthesizer; the engine only reads the answer.

Root-Cause Review:
- Symptom: a name's line in a cell and the short line under it (a company's suffix) read as one paragraph, though the line had room for the suffix.
- Reproduction: synthesis.rs `a_cell_line_with_room_for_the_next_word_says_it_ended` and engine tests.rs `a_caption_cells_block_is_cut_where_a_line_ended`.
- Source: crates/engine/src/compare.rs, `native_blocks`: for a block whose first row is a caption column line, the groups were replaced by one over the whole block.
- Root cause: the underlying assumption, that the block the grouping made is the cell's paragraph, held while the synthesizer made every caption line its own paragraph and had nothing to say about which wrapped; since it judges whether a line ended in its cell, the block's rows can be two paragraphs, and the whole-block group discarded that.
- Evidence: geometry only: a name line from 77 to 333 in a column ending at 381 (the text of the right cell), a word of about 20 to 25 points under it: room 48.
- Scope: the class of caption column blocks: cut only where the line before has a column of its own (text beside it) and the next word fits; a title with nothing beside it keeps its block whole, and every other block is as before.
- Fix strategy: carry the synthesizer's answer to the engine and cut there.
- Regression test: the two tests above.
- Blast radius: a cell's block whose lines end with room for the next word becomes several cell paragraphs. Not run here: no Rust build on this Mac.

## A line's ends are measured to its ink

Reuse Review:
- Need: the right end of each text row as drawn, to compare with a next word measured as drawn.
- Search: crates/edit/src/text.rs:80 (TextLine ink and rect), crates/edit/src/text_regions/grouping.rs:25 (row words), crates/edit/src/text/editor.rs:148 (already measures a draft to the last word), crates/engine/src/compare.rs:262, and installed dependencies in crates/engine/Cargo.toml.
- Native option: TextLine ink boxes, already kept by the interpreter.
- Gap: rows reached the reading with their advance boxes only.
- Decision: extend the row words record with the row's ink box, and use it where the reading measures.
- Duplication check: no second measurement of glyphs; the same boxes are unioned.

Root-Cause Review:
- Symptom: a wrapped line was cut from the line it wrapped to.
- Root cause: two different measures were compared, the room between advance boxes that span trailing spaces and the next word measured as drawn.
- Evidence: measured values from the diagnostic run show row boxes and shared edges past the drawn ends of the same lines.
- Scope: the class of every edge built from row ends on text pages (stack, page, document, centring, columns); recognised pages keep their boxes, and the exported block boxes are unchanged.
- Fix strategy: give the reading the source geometry of what is drawn, so every edge built from it follows.
- Regression test: an engine test fixture whose rows carry typed spaces past the edge a line wraps against.
- Blast radius: a run that follows typed spaces on its row is now seen across a gap, which can cut a row into two lines; right-to-left rows keep the old box.

## A caption block is cut wherever the reading decided a break

Reuse Review:
- Need: the engine must cut a caption block where the synthesizer ended a paragraph on purpose.
- Search: crates/ocr/src/synthesis.rs:1120 (caption lines and the existing flag), crates/engine/src/compare.rs:600 (the block kept whole), crates/export/src/layout.rs:732, and installed dependencies in crates/engine/Cargo.toml.
- Native option: the flag the synthesizer already hands the engine.
- Gap: it was set only for lines with a column of their own.
- Decision: extend the flag to every judged line and rename it for what it says.
- Duplication check: the engine asks no line question of its own.

Root-Cause Review:
- Symptom: a name line and the line under it stayed one paragraph though the synthesizer read two.
- Root cause: the flag's source condition was narrower than the decision it stands for, so the decision did not reach the engine.
- Evidence: the diagnostic run shows the reading ending the line and the flag unset, and the export given one block.
- Scope: the class of caption blocks holding several paragraphs; lines the reading does not judge keep their block unless a measured column shows room.
- Fix strategy: carry the source decision itself to the caller.
- Regression test: an engine test fixture with a name that has nothing beside it, and a capitals title as the counterexample.
- Blast radius: a caption block is now also cut where the reading ends a paragraph for indent, spacing or weight.

## A glyph is blank by what it reads as

Reuse Review:
- Need: tell a drawn letter from a space when the word boxes of a row are built.
- Search: crates/edit/src/text/interp.rs:560 and :815 (the two blank tests), crates/fonts/src/pdf.rs:1159 (is_space and text_of), and installed dependencies in crates/edit/Cargo.toml.
- Native option: the font metrics already give each code its text.
- Gap: the code alone also made a glyph blank, whatever it read as.
- Decision: extend the interpreter with one shared test that both places call.
- Duplication check: it replaces two copies of the same expression.

Root-Cause Review:
- Symptom: a wrapped cell line was cut from the line before it.
- Root cause: the word boxes treated character code 32 as a space, an invariant that holds only for word spacing; a subset font may give that code to a letter, so the letter was left out of the measured word and the word looked narrow enough to have fitted.
- Evidence: in an invented Word table the font's ToUnicode map gives code 32 a capital letter, and the measured first word was short by exactly that letter's width, with the line's left end moved right by the same amount.
- Scope: the class of word boxes, measured word widths and line ends on text pages with such fonts; word spacing still follows the code. The room in a cell is still measured to where the text beside begins, which is past the cell's own edge; that is a separate open limit.
- Fix strategy: correct the source test of blankness, so every measure built on the boxes follows.
- Regression test: a unit test fixture with a letter at code 32, and a plain space at code 32 as the counterexample.
- Blast radius: rows that began or ended with such a letter now measure wider; fonts without a map behave as before.

## A cell ends where its own text shows, not where the text beside begins

Reuse Review:
- Need: the right edge of a column that has text beside it, from the column's own lines.
- Search: crates/ocr/src/synthesis.rs:381 (column marking), :620 (three lines sharing an end) and :600 (a shared page edge), crates/engine/src/compare.rs:470 (document edges), and installed dependencies in crates/ocr/Cargo.toml.
- Native option: the shared-edge test the synthesizer already applies to pages and stacks.
- Gap: the column took the neighbour's start and never looked at the ends of its own lines.
- Decision: extend column marking with the cell's lines and the existing three-line test.
- Duplication check: one edge per column, chosen in the one place it is set.

Root-Cause Review:
- Symptom: a wrapped line in a cell can be taken for one its writer ended.
- Root cause: the edge's source was the start of the next column, which lies a gutter past this one's end, so the invariant that room is measured inside the line's own column did not hold.
- Evidence: in an invented Word table the text beside begins about eleven points past the cell's grid edge, where its right-aligned lines end.
- Scope: the class of columns with text beside them, captions and two-column body text alike. A ragged column with no flush or justified lines shows no edge of its own, and the neighbour's start still bounds it.
- Fix strategy: take the source edge from the column's own lines.
- Regression test: a unit test fixture with a wrap the old edge read as an ending, and a short next word as the counterexample.
- Blast radius: two lines that end together by chance, with different starts, at a cell's furthest reach would be read as its edge and join an ended line.

## A change of letter case ends no paragraph

Reuse Review:
- Need: a wrapped line that changes between capitals and mixed case stays with the line before it.
- Search: crates/ocr/src/synthesis.rs:828 (the continue rule), :943 (the ended test), :898 (the next-word room) and :1200 (the kind of a run), and installed dependencies in crates/ocr/Cargo.toml.
- Native option: the rule that already joins a wrapped line into or out of capitals, and the measured next word.
- Gap: that rule applied only to a paragraph opening in mixed case, and a short line ended whatever the next word's width.
- Decision: extend the existing rule to any measured line and let the measure qualify the short line.
- Duplication check: no new test of wrapping; the word's room is read by one helper.

Root-Cause Review:
- Symptom: a wrapped name was cut wherever it changed letter case.
- Root cause: two stand-ins kept from before words were measured outranked the measure, letter case as the sign of a heading and the share of the column as the sign of an ending, so the invariant that a line wraps when the next word does not fit did not hold.
- Evidence: invented captions exported by an office suite show the cuts at each change of case, with less room than the next word on the line above.
- Scope: the class of wrapped lines on any page, caption cells or body. Lines with no measure keep the old rules, and punctuation that ends a sentence still ends the line for this rule.
- Fix strategy: let the measured source evidence decide in the rule and in the ended test, and read a run that goes on in mixed case as text.
- Regression test: a unit test fixture of a name changing case and back, with a capitals line that had room as the counterexample.
- Blast radius: a full-width line of plain capitals set close above text at the same edge, with no room for its first word, now joins it.

## A line past every edge has no measured room

Reuse Review:
- Need: tell a line whose next word did not fit from a line with no room measured at all.
- Search: crates/ocr/src/synthesis.rs:857 (the case-change rule) and :924 (the room), and installed dependencies in crates/ocr/Cargo.toml.
- Native option: the existing edge search and the word measure.
- Gap: its answer was yes or no, so no edge read as no room, a wrap.
- Decision: extend the one search to say when it has no answer.
- Duplication check: the same edges, searched in one place.

Root-Cause Review:
- Symptom: a name line and the address line under it became one paragraph.
- Root cause: with no edge at or past the line's end, the source fell back to the page edge behind it, so an unknown room was read as none and a wrap was claimed that the geometry never showed.
- Evidence: on a measured page the joined line ends past the body's justified edge, while the same line elsewhere, inside its edge, is cut.
- Scope: the class of lines past every known edge. The rule for a paragraph opening in capitals now needs the measure to show the wrap; paragraphs opening in mixed case are as before.
- Fix strategy: give the source answer three values and let the new rule act only on a shown wrap.
- Regression test: a unit test fixture with a capitals name past the body's edge over an address line; the case-change fixture stays.
- Blast radius: a capitals paragraph whose line runs past every edge is no longer joined across a change of case.

## One edge says whether a line ended

Reuse Review:
- Need: the ended test and the next-word room must measure against one edge.
- Search: crates/ocr/src/synthesis.rs:924 (the room) and :950 (the ended test), and installed dependencies in crates/ocr/Cargo.toml.
- Native option: the three-valued room.
- Gap: the ended test took its own edge to qualify a short line.
- Decision: reuse the room's answer and keep the share of the column only for no answer.
- Duplication check: the second edge and subtraction are removed.

Root-Cause Review:
- Symptom: two tests of one line could disagree about its edge.
- Root cause: the ended test kept its own source for the edge beside the room's, so no single invariant said what a line was measured against.
- Evidence: the two expressions in the file name different edges.
- Scope: the class of short lines whose next word is measured.
- Fix strategy: one source answers, and the stand-in applies only when it has none.
- Regression test: the case-change and past-edge unit test fixtures.
- Blast radius: a short line under an edge that three lines of its stack share, or the document's pages share, is now measured against it and can join where the column's share used to cut it.

## Two ends alone do not set a page's margin

Reuse Review:
- Need: the right edge of a page none of whose lines fill its column.
- Search: crates/ocr/src/synthesis.rs:563 (the page frame and its column edge), crates/engine/src/compare.rs:466 (document edges), and installed dependencies in crates/ocr/Cargo.toml.
- Native option: the column edge and the document edges the engine already collects.
- Gap: the page's edge was taken from any two ends and never checked against the document.
- Decision: extend the frame's edge with that check.
- Duplication check: no new collection of edges.

Root-Cause Review:
- Symptom: a capitals name line joined the address line under it.
- Root cause: the page's edge source accepted the outermost pair of ends, which unrelated lines reach by chance, so a place short of the margin was treated as the margin.
- Evidence: measured values give a page edge short of the margin the other pages share, on a page with no full line.
- Scope: the class of pages whose edge only two lines reach while the document shares one further out. A page with three lines at its edge, or with no further document edge, is as before.
- Fix strategy: confirm the edge at its source and take the document's where it is not confirmed.
- Regression test: a unit test fixture of such a page with a shared margin.
- Blast radius: centring and title width on such a page are judged against the wider column; a narrow page whose edge two lines reach now measures to the document's margin.

## Every stack of a cell takes the cell's edge

Reuse Review:
- Need: a right edge for a stack of a ruled-less cell that has no text beside its own rows.
- Search: crates/ocr/src/synthesis.rs:381 (column marking) and the cell edge below it, and installed dependencies in crates/ocr/Cargo.toml.
- Native option: the column bound and cell edge already found for another stack of the same cell.
- Gap: each stack was bounded only by text on its own rows.
- Decision: extend column marking so that stacks of one cell share the bound.
- Duplication check: the cell edge is still found in one function.

Root-Cause Review:
- Symptom: a name wrapped low in a cell was cut at every line.
- Root cause: the source of a column was the stack of lines, while the edge belongs to the cell; a blank line or a centred line splits the cell, and only the stack level with the text beside had a bound.
- Evidence: measured values from an invented file show the upper stack bounded at the cell edge and the lower one with no column, measured to the page margin.
- Scope: the class of cells in several stacks with text beside one of them. A cell with nothing beside any stack keeps the page edge.
- Fix strategy: give the bound to the source structure it belongs to, limited by the lines that cross the gutter.
- Regression test: a unit test fixture of such a cell, with a line that had room as the counterexample and the lines set right and centred kept apart.
- Blast radius: lines at the margin above or below a two-column block, with no full line between, are now measured against its gutter and can join where they were cut.
