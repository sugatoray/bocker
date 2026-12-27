"""Refresh the inline snapshot in the self-contained Bocker dashboard."""
from pathlib import Path
import json
import re
from datetime import date

ROOT = Path(__file__).resolve().parents[1]
PAGE = ROOT / "docs/feature-dashboard.html"
START = '<script type="application/json" id="snapshot">'


def bullets(path, pattern):
    section = None
    for line in (ROOT / path).read_text().splitlines():
        if line.startswith("## "):
            section = line[3:]
        if match := re.fullmatch(pattern, line):
            yield section, match.groups()


def refresh():
    head, rest = PAGE.read_text().split(START)
    previous, tail = rest.split("</script>", 1)
    labels = {item["detail"]: (item["area"], item["title"])
              for item in json.loads(previous)["items"]}
    items = []
    for group, (mark, detail) in bullets("docs/.scrolls/PLAN.md", r"- \[([x ])\] (.+)"):
        area, title = labels.get(detail, (group, detail.replace(chr(96), "")))
        items.append(dict(area=area, title=title, done=mark == "x", detail=detail))
    features = {}
    for group, (text,) in bullets("meta/FEATURES.md", r"- (.+)"):
        features.setdefault(group, []).append(text)
    limits = [line for _, (line,) in bullets("docs/.scrolls/GAP_ANALYSIS.md", r"- (.+)")]
    data = dict(date=date.today().isoformat(), items=items, features=features, limits=limits)
    snapshot = json.dumps(data, ensure_ascii=False, indent=2).replace("<", r"\u003c")
    PAGE.write_text(head + START + "\n" + snapshot + "\n</script>" + tail)


if __name__ == "__main__":
    refresh()
