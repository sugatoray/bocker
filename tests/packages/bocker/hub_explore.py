"""Browser check of the Explore section, with a stand-in for the page and Docker Hub.

Pass a Chromium executable. No Bocker binary is needed.
"""

import argparse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import threading
from urllib.parse import parse_qs, urlsplit

from playwright.sync_api import expect, sync_playwright

SOURCE = Path(__file__).resolve().parents[3] / "src/packages/bocker/src"
FILES = {
    "/explore.js": (SOURCE / "hub/ui/explore.js", "text/javascript"),
    "/markdown.js": (SOURCE / "hub/ui/markdown.js", "text/javascript"),
    "/explore.css": (SOURCE / "hub/ui/explore.css", "text/css"),
    "/page.css": (SOURCE / "local_registry/ui/registry.css", "text/css"),
}
PAGE = """<!doctype html><html lang="en"><meta charset="utf-8">
<meta name="viewport" content="width=device-width"><title>Explore</title>
<link rel="stylesheet" href="/page.css"><link rel="stylesheet" href="/explore.css">
<main></main><script type="module" src="/frame.js"></script></html>"""
FRAME = """import { mount } from '/explore.js';
window.pulled = [];
const api = {
  async get(path) {
    const response = await fetch(path);
    const body = await response.json();
    if (!response.ok) throw new Error(body.message);
    return body;
  },
  pull: (image) => window.pulled.push(image),
};
window.leave = mount(document.querySelector('main'), api);
"""
POLICY = "default-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'none'"
README = """# Quick reference
<img src=x onerror="window.hacked = 1"><script>window.hacked = 1</script>
Read [the guide](https://example.com/guide), not [this](javascript:window.hacked=1).

- one `code`
- **two**

```console
$ docker run <b>postgres</b>
```
"""


def image(name, official):
    return {"name": name, "description": f"About {name}", "stars": 15072, "pulls": 13677203284, "official": official}


def tag(name):
    platforms = [{"platform": "linux/arm64/v8", "digest": "sha256:b", "size": 168458279}]
    return {"name": name, "digest": "sha256:a", "updated": "2026-12-22T16:08:39Z", "platforms": platforms}


def answer(path, query):
    page = query.get("page", "1")
    if path == "/api/hub/search":
        if query["q"] == "limited":
            return 429, {"message": "try again later"}
        if query["q"] == "nothing":
            return 200, {"pages": 0, "results": []}
        names = [("postgres", True), ("cimg/postgres", False)] if page == "1" else [("other/postgres", False)]
        return 200, {"pages": 2, "results": [image(*entry) for entry in names]}
    if path == "/api/hub/repository":
        return 200, {**image(query["name"], "/" not in query["name"]), "readme": README, "updated": None}
    if path == "/api/hub/tags":
        if query["filter"]:
            return 200, {"count": 1, "more": False, "tags": [tag(query["filter"])]}
        if query["name"] == "cimg/postgres":
            return 200, {"count": 1, "more": False, "tags": [tag("19.0")]}
        return 200, {"count": 2, "more": page == "1", "tags": [tag("latest" if page == "1" else "18")]}
    return 404, {"message": "not found"}


class Server(BaseHTTPRequestHandler):
    def do_GET(self):
        url = urlsplit(self.path)
        status, kind = 200, "text/html"
        if url.path == "/":
            body = PAGE.encode()
        elif url.path == "/frame.js":
            body, kind = FRAME.encode(), "text/javascript"
        elif url.path in FILES:
            file, kind = FILES[url.path]
            body = file.read_bytes()
        else:
            query = {key: values[0] for key, values in parse_qs(url.query, keep_blank_values=True).items()}
            status, reply = answer(url.path, query)
            body, kind = json.dumps(reply).encode(), "application/json"
        self.send_response(status)
        self.send_header("Content-Type", f"{kind}; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Content-Security-Policy", POLICY)
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *arguments):
        pass


def check(page, url, screenshot):
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto(url)
    cards = page.locator(".explore-results > li")
    expect(cards).to_have_count(2)
    expect(cards.first).to_contain_text("13.7B pulls")
    page.get_by_role("button", name="Show more").click()
    expect(cards).to_have_count(3)
    page.get_by_label("Official images only").check()
    expect(cards).to_have_count(1)
    page.get_by_label("Official images only").uncheck()

    search = page.get_by_role("searchbox", name="Search Docker Hub")
    for term, message in (("limited", "try again later"), ("nothing", "No images found.")):
        search.fill(term)
        search.press("Enter")
        expect(page.get_by_role("status")).to_have_text(message)
    search.fill("postgres")
    search.press("Enter")

    page.get_by_role("button", name="postgres", exact=True).click()
    expect(page.get_by_role("heading", name="postgres", exact=True)).to_be_visible()
    expect(page.get_by_text("bocker pull postgres:latest")).to_be_visible()
    expect(page.get_by_text("arm64/v8 (168.5 MB)")).to_be_visible()

    # The description comes from strangers: no markup or script of it runs.
    readme = page.locator(".explore-readme")
    expect(readme.get_by_role("link")).to_have_count(1)
    expect(readme.get_by_role("link")).to_have_attribute("href", "https://example.com/guide")
    expect(readme.locator("img, script, b")).to_have_count(0)
    expect(readme.locator("pre")).to_have_text("$ docker run <b>postgres</b>")
    expect(readme.locator("li")).to_have_count(2)
    assert page.evaluate("window.hacked") is None

    page.get_by_role("button", name="Show more").click()
    page.get_by_role("button", name="Select 18").click()
    page.get_by_role("button", name="Pull", exact=True).click()
    assert page.evaluate("window.pulled") == ["postgres:18"]
    page.get_by_role("searchbox", name="Find a tag").fill("alpine")
    page.get_by_role("button", name="Find", exact=True).click()
    expect(page.locator(".explore tbody tr")).to_have_count(1)
    if screenshot:
        page.screenshot(path=screenshot, full_page=True)

    for width in (1200, 390):
        page.set_viewport_size({"width": width, "height": 800})
        assert page.evaluate("document.documentElement.scrollWidth") <= width, f"too wide at {width}px"

    # Without a `latest` tag, the newest one is chosen.
    page.get_by_role("button", name="Back to Explore").click()
    expect(cards).to_have_count(2)
    page.get_by_role("button", name="cimg/postgres").click()
    expect(page.get_by_text("bocker pull cimg/postgres:19.0")).to_be_visible()
    page.get_by_role("button", name="Back to Explore").click()
    expect(cards).to_have_count(2)
    page.evaluate("window.leave()")
    expect(page.locator(".explore")).to_have_count(0)
    assert not errors, errors


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("chromium")
    parser.add_argument("--screenshot")
    options = parser.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", 0), Server)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=options.chromium)
        try:
            check(browser.new_page(), f"http://127.0.0.1:{server.server_port}/", options.screenshot)
        finally:
            browser.close()
            server.shutdown()
    print("Explore works in the browser")
