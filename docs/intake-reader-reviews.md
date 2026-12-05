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
