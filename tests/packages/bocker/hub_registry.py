"""Browser check of the My registry section, with a real local registry.

Pass the Bocker binary and a Chromium executable.
"""

import argparse
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile

from playwright.sync_api import expect, sync_playwright

from themes import show_theme

PASSWORD = "browser-fixture-password"
# A label comes from whoever built the image.
ACCENTS = "pässwörd-für-tests"
MARKUP = "<img src=x onerror=window.hacked=1>"


def check_answers(page, button, heading, main, go, sign_in):
    """Answers that a real registry seldom gives, on the page of team/app."""
    images = "**/api/registry/api/image?*"
    catalog = "**/api/registry/api/repositories"

    def answer(status, body):
        return lambda route: route.fulfill(status=status, json=body)

    def reopen():
        go("My registry")
        main.get_by_role("link", name="team/app").click()

    # An image for two platforms, and one without any.
    variant = {"imageId": "sha256:1", "layers": 2, "size": 5, "labels": {}}
    platforms = [{**variant, "platform": "linux/amd64"}, {**variant, "platform": "linux/arm64/v8", "size": 7}]
    page.route(images, answer(200, {"digest": "sha256:0", "canDelete": False, "variants": platforms}))
    reopen()
    row = page.get_by_role("row").filter(has=button("Details of v2"))
    expect(row).to_contain_text("amd64, arm64/v8")
    expect(page.get_by_text("linux/arm64/v8", exact=True)).to_be_visible()
    page.unroute(images)
    page.route(images, answer(200, {"digest": "sha256:0", "canDelete": False, "variants": []}))
    reopen()
    expect(row).to_contain_text("Unknown")
    page.unroute(images)

    # A tag that can't be read leaves the rest of the page.
    page.route(images, answer(403, {}))
    reopen()
    expect(page.get_by_role("alert")).to_have_text("Your account may not do this in this repository.")
    expect(button("Details of v2")).to_be_visible()
    page.unroute(images)

    # Many tags: three requests at a time, and the focus stays on its button.
    tags = [{"name": f"t{number}", "updated": "2026-12-31T00:00:00Z"} for number in range(8)]
    waiting = []
    page.route(catalog, answer(200, {"repositories": [{"name": "team/app", "tags": tags}]}))
    page.route(images, waiting.append)
    reopen()
    expect(button("Details of t7")).to_be_visible()
    page.wait_for_timeout(200)
    assert len(waiting) == 3, len(waiting)
    button("Details of t0").focus()
    waiting[0].fulfill(json={"digest": "sha256:0", "canDelete": True, "variants": platforms})
    expect(button("Delete t0")).to_be_visible()
    expect(button("Details of t0")).to_be_focused()

    # A late answer changes nothing after the user has moved on.
    go("My registry")
    expect(heading("My registry")).to_be_visible()
    waiting[1].fulfill(status=401, json={})
    page.wait_for_timeout(200)
    expect(heading("My registry")).to_be_visible()
    page.unroute(images)

    # An unexpected failure can be tried again.
    page.unroute(catalog)
    page.route(catalog, answer(500, {"message": "The disk is full."}))
    button("Refresh").click()
    expect(page.get_by_role("alert")).to_have_text("The disk is full.")
    page.unroute(catalog)
    button("Try again").click()
    expect(main.get_by_role("link", name="team/app")).to_be_visible()

    # An account that stops working leads back to the sign-in.
    page.route(catalog, answer(401, {}))
    button("Refresh").click()
    expect(heading("Sign in to your registry")).to_be_visible()
    expect(page.get_by_role("alert")).to_contain_text("did not accept this username and password")
    page.unroute(catalog)
    sign_in("builder")
    expect(main.get_by_role("link", name="team/app")).to_be_visible()


def check(binary, chromium, screenshots):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        address = f"127.0.0.1:{port}"
        env = {**os.environ, "BOCKER_REGISTRY_PORT": str(port), "HOME": str(root)}
        for name in ("BOCKER_HOST", "BOCKER_MACHINE_DRIVER"):
            env.pop(name, None)
        homes = {name: {**env, "BOCKER_HOME": str(root / name)} for name in ("registry", "page")}

        def bocker(home, *arguments, data=None):
            run = subprocess.run(
                [binary, *arguments], env=homes[home], input=data, text=True, capture_output=True, timeout=30
            )
            assert run.returncode == 0, run.stderr
            return run.stdout

        def serve():
            server = subprocess.Popen(
                [binary, "registry", "serve"], env=homes["registry"], text=True, stdout=subprocess.PIPE
            )
            assert address in server.stdout.readline()
            return server

        for user in ("builder", "reader"):
            bocker("registry", "registry", "user", "add", user, "--password-stdin", data=f"{PASSWORD}\n")
        bocker("registry", "registry", "user", "add", "zoë", "--password-stdin", data=f"{ACCENTS}\n")
        bocker("registry", "registry", "user", "grant", "reader", "team/app", "--role", "read")
        context = root / "context"
        context.mkdir()
        (context / "Dockerfile").write_text(f'FROM scratch\nCOPY payload /payload\nLABEL note="{MARKUP}"\n')
        (context / "payload").write_text("My registry")

        def push(*names):
            for name in names:
                bocker("page", "build", "-t", f"{address}/{name}", str(context))
                bocker("page", "push", "--insecure-registry", f"{address}/{name}")

        registry = None
        page_server = subprocess.Popen(
            [binary, "ui", "--no-open", "--port", "0"], env=homes["page"], text=True, stdout=subprocess.PIPE
        )
        try:
            url = re.search(r"http://\S+", page_server.stdout.readline())[0]
            with sync_playwright() as playwright:
                browser = playwright.chromium.launch(executable_path=chromium)
                window = browser.new_context(
                    viewport={"width": 1280, "height": 860}, permissions=["clipboard-read", "clipboard-write"]
                )
                page = window.new_page()
                problems = []
                page.on("pageerror", lambda error: problems.append(str(error)))
                page.on("console", lambda line: problems.append(line.text) if "Security" in line.text else None)
                button = lambda name: page.get_by_role("button", name=name, exact=True)
                heading = lambda name: page.get_by_role("heading", name=name, exact=True)
                dialog = page.get_by_role("dialog")

                def shot(name):
                    for theme in ("dark", "light"):
                        show_theme(page, theme)
                        if screenshots:
                            page.screenshot(path=screenshots / f"registry-{name}-{theme}.png")

                def go(name):
                    page.get_by_role("navigation").get_by_role("link", name=name).click()

                def sign_in(user, password=PASSWORD):
                    page.get_by_label("Username").fill(user)
                    page.get_by_label("Password").fill(password)
                    button("Sign in").click()

                page.goto(url)
                go("My registry")
                expect(heading("Your registry isn’t running")).to_be_visible()
                shot("stopped")
                registry = serve()
                button("Try again").click()
                shot("sign-in")
                sign_in("builder", "wrong")
                expect(page.get_by_text("did not accept this username and password")).to_be_visible()
                sign_in("builder")
                expect(heading("No images yet")).to_be_visible()
                expect(page.get_by_text(f"{address}, signed in as builder")).to_be_visible()
                for line in (
                    f"bocker login --insecure-registry -u builder --password-stdin {address}",
                    f"bocker tag my-app:latest {address}/my-app:latest",
                    f"bocker push --insecure-registry {address}/my-app:latest",
                ):
                    expect(page.get_by_text(line, exact=True)).to_be_visible()

                bocker("page", "login", "--insecure-registry", "-u", "builder", "--password-stdin", address,
                       data=f"{PASSWORD}\n")
                push("team/app:v1", "team/app:v2", "tools/backup:latest")
                button("Refresh").click()
                main = page.get_by_role("main")
                expect(main.get_by_role("link", name="tools/backup")).to_be_visible()
                shot("list")
                page.get_by_label("Filter repositories").fill("TEAM")
                expect(main.get_by_role("link", name="tools/backup")).to_have_count(0)
                page.get_by_label("Filter repositories").fill("nothing")
                expect(page.get_by_text("No repository matches this filter.")).to_be_visible()
                page.get_by_label("Filter repositories").fill("team")
                main.get_by_role("link", name="team/app").click()

                # The newest tag's details, with the label as text.
                expect(page.get_by_text(f"bocker pull --insecure-registry {address}/team/app:v2")).to_be_visible()
                expect(page.get_by_text(f"note={MARKUP}")).to_be_visible()
                button("Details of v1").click()
                expect(heading("team/app:v1")).to_be_focused()
                shot("repository")
                copy = button("Copy")
                copy.click()
                expect(button("Copied")).to_be_visible()
                assert page.evaluate("navigator.clipboard.readText()") == (
                    f"bocker pull --insecure-registry {address}/team/app:v1"
                )
                check_answers(page, button, heading, main, go, sign_in)

                # The sign-in stays while the page is open, and is not stored.
                go("Explore")
                go("My registry")
                main.get_by_role("link", name="team/app").click()
                assert "browser-fixture" not in page.evaluate(
                    "JSON.stringify([{...sessionStorage}, {...localStorage}, document.cookie])"
                )

                # A tag that changed under the page isn't deleted.
                expect(button("Delete v1")).to_be_visible()
                (context / "payload").write_text("changed")
                push("team/app:v1")
                button("Delete v1").click()
                dialog.get_by_role("button", name="Delete", exact=True).click()
                expect(dialog.get_by_text("This tag has changed")).to_be_visible()
                dialog.get_by_role("button", name="Cancel").click()
                go("My registry")
                main.get_by_role("link", name="team/app").click()
                button("Delete v1").click()
                dialog.get_by_role("button", name="Delete", exact=True).click()
                expect(button("Details of v1")).to_have_count(0)
                expect(button("Details of v2")).to_be_visible()

                page.set_viewport_size({"width": 390, "height": 844})
                assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
                page.set_viewport_size({"width": 1280, "height": 860})

                # A reader sees only what it may read, and can't delete.
                button("Sign out").click()
                sign_in("reader")
                expect(button("Details of v2")).to_be_visible()
                expect(page.get_by_text(f"note={MARKUP}")).to_be_visible()
                expect(button("Delete v2")).to_have_count(0)
                go("My registry")
                expect(main.get_by_role("link", name="team/app")).to_be_visible()
                expect(main.get_by_role("link", name="tools/backup")).to_have_count(0)
                page.goto(page.url.split("#")[0] + "#registry/tools/backup")
                expect(page.get_by_text("your account may not read it")).to_be_visible()

                # Accents survive the sign-in.
                button("Sign out").click()
                sign_in("zoë", ACCENTS)
                expect(page.get_by_text(f"{address}, signed in as zoë")).to_be_visible()

                registry.kill()
                registry.wait()
                button("Refresh").click()
                expect(heading("Your registry isn’t running")).to_be_visible()
                assert not problems, problems
                assert page.evaluate("window.hacked") is None
                browser.close()
        finally:
            for server in (registry, page_server):
                if server:
                    server.kill()
                    server.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("chromium")
    parser.add_argument("--screenshots", type=Path, help="keep pictures of the screens in this folder")
    options = parser.parse_args()
    if options.screenshots:
        options.screenshots.mkdir(parents=True, exist_ok=True)
    check(options.binary.resolve(), options.chromium, options.screenshots)
    print("My registry works in the browser")
