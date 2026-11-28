"""Run the steps LitigusAI's intake_exemplar `read` sends (shared/core/document_capability_tools.py,
_run_intake_exemplar) against one PDF and fail unless every step succeeds and text comes back.

Usage: run_intake.py PDFCRAFT_CLI SOURCE.pdf WORK_DIR [--force-ocr]
"""

import json
import subprocess
import sys
import zipfile
from pathlib import Path

cli, source, work = Path(sys.argv[1]), Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve()
force_ocr = "--force-ocr" in sys.argv
work.mkdir(parents=True, exist_ok=True)
docx = work / f"{source.stem}.read.docx"
steps = [
    {"tool": "doc_open", "args": {"path": str(source)}},
    {"tool": "ocr_words", "args": {"doc": 1, "retain_review": True, "dpi": 300, "force_ocr": force_ocr}},
    {"tool": "ocr_recognize", "args": {"doc": 1, "dpi": 300, "force_ocr": force_ocr}},
    {"tool": "text_extract", "args": {"doc": 1}},
    {"tool": "doc_export_office", "args": {"doc": 1, "path": str(docx)}},
]
script = work / f"{source.stem}.steps.json"
script.write_text(json.dumps(steps, indent=2), encoding="utf-8")
done = subprocess.run([str(cli), "run", "--script", str(script), "--report"], capture_output=True, text=True, timeout=300)
report = json.loads(done.stdout or "{}")
(work / f"{source.stem}.report.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
statuses = {step.get("tool"): step.get("status") for step in report.get("steps") or []}


def first(tool):
    for step in report.get("steps") or []:
        if step.get("tool") == tool and step.get("result"):
            return step["result"][0]
    return {}


words = sum(len(page.get("words") or []) for page in first("ocr_words").get("pages") or [])
text = "\n".join(str(page.get("text") or "") for page in first("text_extract").get("pages") or [])
body = ""
if docx.is_file():
    with zipfile.ZipFile(docx) as archive:
        body = archive.read("word/document.xml").decode("utf-8")
summary = {
    "source": source.name, "exit": done.returncode, "statuses": statuses, "ocr_words": words,
    "text_characters": len(text), "docx_bytes": docx.stat().st_size if docx.is_file() else 0,
    "docx_paragraphs": body.count("<w:p>") + body.count("<w:p "), "text_head": text[:200],
}
print(json.dumps(summary, indent=2))
if done.returncode or set(statuses.values()) != {"ok"} or not text.strip() or not body:
    print(done.stderr, file=sys.stderr)
    sys.exit(1)
