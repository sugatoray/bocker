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

PASSWORD = "browser-fixture-password"
# A label comes from whoever built the image.
MARKUP = "<img src=x onerror=window.hacked=1>"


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
                page = browser.new_page(viewport={"width": 1280, "height": 860})
                problems = []
                page.on("pageerror", lambda error: problems.append(str(error)))
                page.on("console", lambda line: problems.append(line.text) if "Security" in line.text else None)
                button = lambda name: page.get_by_role("button", name=name, exact=True)
                heading = lambda name: page.get_by_role("heading", name=name, exact=True)
                dialog = page.get_by_role("dialog")

                def shot(name):
                    if screenshots:
                        page.screenshot(path=screenshots / f"registry-{name}.png")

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

                bocker("page", "login", "--insecure-registry", "-u", "builder", "--password-stdin", address,
                       data=f"{PASSWORD}\n")
                push("team/app:v1", "team/app:v2", "tools/backup:latest")
                button("Refresh").click()
                main = page.get_by_role("main")
                expect(main.get_by_role("link", name="tools/backup")).to_be_visible()
                shot("list")
                page.get_by_label("Filter repositories").fill("TEAM")
                expect(main.get_by_role("link", name="tools/backup")).to_have_count(0)
                main.get_by_role("link", name="team/app").click()

                # The newest tag's details, with the label as text.
                expect(page.get_by_text(f"bocker pull --insecure-registry {address}/team/app:v2")).to_be_visible()
                expect(page.get_by_text(f"note={MARKUP}")).to_be_visible()
                button("Details of v1").click()
                expect(heading("team/app:v1")).to_be_focused()
                shot("repository")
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
