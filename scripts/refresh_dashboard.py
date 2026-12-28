"""Refresh the inline snapshot in the self-contained Bocker dashboard."""
from pathlib import Path
import json
import re
from datetime import date

ROOT = Path(__file__).resolve().parents[1]
PAGE = ROOT / "docs/feature-dashboard.html"
# The mark of a PLAN.md ticket, and what the page calls it.
STATUS = {"x": "Implemented", "u": "UAT pending", "~": "WIP", " ": "Remaining"}
START = '<script type="application/json" id="snapshot">'


def bullets(text, pattern):
    section = None
    for line in text.splitlines():
        if line.startswith("## "):
            section = line[3:]
        if match := re.fullmatch(pattern, line):
            yield section, match.groups()


def checklist(text, labels):
    """Return the tickets of PLAN.md. `labels` keeps the area and title of a known ticket."""
    items = []
    for group, (mark, detail) in bullets(text, r"- \[(.)\] (.+)"):
        if mark not in STATUS:
            raise ValueError(f"PLAN.md has an unknown mark [{mark}]: {detail}")
        area, title = labels.get(detail, (group, detail.replace(chr(96), "")))
        items.append(dict(area=area, title=title, status=STATUS[mark], detail=detail))
    return items


def inventory(text):
    """Return {area: [{title, detail}]} from `## area` and `### feature` headings."""
    areas, area, feature = {}, None, None
    for number, line in enumerate(text.splitlines(), 1):
        if line.startswith("## "):
            area, feature = areas.setdefault(line[3:], []), None
        elif area is None:
            continue  # the introduction
        elif line.startswith("### "):
            feature = dict(title=line[4:], detail=[])
            area.append(feature)
        elif feature:
            feature["detail"].append(line)
        elif line.strip():
            raise ValueError(f"FEATURES.md line {number} is not below a ### heading: {line}")
    for feature in sum(areas.values(), []):
        feature["detail"] = "\n".join(feature["detail"]).strip()
        if not feature["detail"]:
            raise ValueError(f"FEATURES.md has no text for {feature['title']}")
    return areas


def refresh():
    head, rest = PAGE.read_text().split(START)
    previous, tail = rest.split("</script>", 1)
    labels = {item["detail"]: (item["area"], item["title"])
              for item in json.loads(previous)["items"]}
    items = checklist((ROOT / "docs/.scrolls/PLAN.md").read_text(), labels)
    features = inventory((ROOT / "meta/FEATURES.md").read_text())
    limits = [line for _, (line,) in bullets((ROOT / "docs/.scrolls/GAP_ANALYSIS.md").read_text(), r"- (.+)")]
    data = dict(date=date.today().isoformat(), items=items, features=features, limits=limits)
    snapshot = json.dumps(data, ensure_ascii=False, indent=2).replace("<", r"\u003c")
    PAGE.write_text(head + START + "\n" + snapshot + "\n</script>" + tail)


if __name__ == "__main__":
    refresh()
