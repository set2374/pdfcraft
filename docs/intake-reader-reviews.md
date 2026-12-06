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

## A margin mark is not a table's column: `crates/export/src/layout.rs`

Root-Cause Review:
- Symptom: a page of body paragraphs is written as a table with a 231-word cell and a one-letter cell (the complaint, page 5), which also merges the numbered paragraphs inside it into one.
- Root cause: the underlying fault is `tables` (layout.rs, `flush`): a run is a table when it has three rows (two columns) or any rows (three columns), and the run's rows include the single-cell rows taken in above and below it ("a header band, a totals row"). One row of two cells with a full-width line above and below it is therefore three rows. The two cells here are a paragraph and a letter the recogniser read from a speck at the right margin.
- Evidence: page 5 of the scan alone, exported at build cd5b3d9, has the table; with the one margin mark deleted from the text layer it has none (two other marks on the page can be deleted without effect). The blocks' own boxes are not observable without a build, so the path through `flush` (one row of cells plus the spanning rows above and below it) is read from the code and from this experiment, and is to be confirmed on the build. The contract in the doc comment of `tables` ("two columns of two rows are a table only when ruled") counts the rows of cells, not the rows taken in.
- Scope: any unruled page with one row of cells side by side between lines that span both columns; a real table has two or more such rows.
- Fix strategy: count the run's rows that hold cells side by side (`grid_rows`) for the table's size: at least two rows for any table, and three for two columns without rules.
- Regression test: export/src/tests.rs, `one_row_of_two_cells_between_full_width_lines_is_not_a_table` (three page widths; three rows is a table, two unruled rows are not).
- Blast radius: tables of text-layer PDFs with a single row between spanning lines are now paragraphs; the existing grid, span, bullet, continuation and ruled tests all have two or more rows of cells.
