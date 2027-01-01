"""Browser smoke test. Pass the Bocker binary and a Chromium executable."""

import argparse
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright

from themes import check_brand, check_brightness, check_contrast_amount, check_contrast_switch, check_look_in_tabs, check_looks, show_theme, until


def check_themes(page):
    """The gear holds the choice, and the button switches at once."""
    root = page.locator("html")
    page.emulate_media(color_scheme="dark")
    expect(root).to_have_attribute("data-theme", "dark")
    page.emulate_media(color_scheme="light")
    expect(root).to_have_attribute("data-theme", "light")

    page.get_by_role("button", name="Switch to dark colors").click()
    expect(root).to_have_attribute("data-theme", "dark")
    page.reload()  # Before the sign-in: the page forgets that on a reload.
    expect(root).to_have_attribute("data-theme", "dark")

    # Another open tab follows.
    tab = page.context.new_page()
    tab.emulate_media(color_scheme="light")
    tab.goto(page.url)
    expect(tab.locator("html")).to_have_attribute("data-theme", "dark")
    page.evaluate("document.addEventListener('bocker-theme', (event) => { window.changed = event.detail; })")
    tab.get_by_role("button", name="Switch to light colors").click()
    expect(root).to_have_attribute("data-theme", "light")
    assert page.evaluate("window.changed") == "light"
    tab.get_by_role("button", name="Switch to dark colors").click()
    expect(root).to_have_attribute("data-theme", "dark")
    tab.close()

    page.get_by_role("button", name="Settings", exact=True).click()
    settings = page.get_by_role("dialog", name="Settings")
    expect(settings.get_by_label("Dark", exact=True)).to_be_checked()
    settings.get_by_label("Light", exact=True).check()
    expect(root).to_have_attribute("data-theme", "light")
    settings.get_by_label("Same as the system").check()
    page.emulate_media(color_scheme="dark")
    expect(root).to_have_attribute("data-theme", "dark")
    page.emulate_media(color_scheme="light")
    settings.get_by_role("button", name="Done").click()
    expect(settings).to_be_hidden()
    check_brand(page)
    check_contrast_switch(page)
    check_contrast_amount(page)
    check_brightness(page)
    check_looks(page)
    check_look_in_tabs(page)


def check_contrast(page, screenshot):
    """Text is readable in both themes (WCAG AA)."""
    for theme in ("dark", "light"):
        show_theme(page, theme)
        if screenshot:
            path = Path(screenshot)
            page.screenshot(path=path.with_stem(f"{path.stem}-{theme}"), full_page=True)


def check_answers(page, host, sign_in):
    """What a small registry seldom shows, with answers of a stand-in."""
    images, catalog = "**/api/image?*", "**/api/repositories"
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    tag = page.get_by_label("Tag", exact=True)

    def answer(status, body):
        return lambda route: route.fulfill(status=status, json=body)

    def tags(*names):
        return [{"name": name, "digest": "sha256:0", "updated": "2026-12-31T00:00:00Z"} for name in names]

    def layers(platform, size):
        return {"platform": platform, "imageId": f"sha256:{size}", "size": size, "layers": 2, "labels": {}}

    button("Sign out").click()
    page.get_by_label("Username").fill("builder")
    page.get_by_label("Password").fill("wrong")
    button("Sign in").click()
    expect(page.get_by_role("alert")).to_have_text("The registry did not accept those credentials.")

    page.route(catalog, answer(200, {"repositories": []}))
    sign_in("builder")
    expect(page.get_by_text(f"bocker push --insecure-registry {host}/my-image:latest", exact=True)).to_be_visible()
    expect(page.get_by_text("No repositories", exact=True)).to_be_visible()
    page.unroute(catalog)

    # `latest` comes first, and a refresh keeps the user's choice.
    page.route(catalog, answer(200, {"repositories": [
        {"name": "a/one", "tags": tags("alpha", "latest")}, {"name": "b/two", "tags": tags("only")},
    ]}))
    platforms = [layers("linux/amd64", 512), layers("linux/arm64", 3 * 1024**2)]
    page.route(images, answer(200, {"digest": "sha256:0", "canDelete": True, "variants": platforms}))
    button("Refresh repositories").click()
    expect(tag).to_have_value("latest")
    expect(page.get_by_text("512 B", exact=True)).to_be_visible()
    page.get_by_label("Platform variant").select_option("linux/arm64")
    expect(page.get_by_text("3 MiB", exact=True)).to_be_visible()
    expect(page.get_by_text(f"sha256:{3 * 1024**2}", exact=True)).to_be_visible()
    tag.select_option("alpha")
    expect(page.get_by_text(f"bocker pull --insecure-registry {host}/a/one:alpha")).to_be_visible()
    with page.expect_response(images):  # The page reads the image again after the list.
        button("Refresh repositories").click()
    expect(tag).to_have_value("alpha")

    # A tag that changed under the page isn't deleted.
    page.unroute(images)
    sent = []

    def conflict(route):
        sent.append(route.request.headers.get("if-match"))
        answer(412, {})(route)

    page.route(images, lambda route: conflict(route) if route.request.method == "DELETE"
               else answer(200, {"digest": "sha256:0", "canDelete": True, "variants": platforms})(route))
    button("Delete tag").click()
    page.get_by_role("dialog", name="Delete tag?").get_by_role("button", name="Delete tag").click()
    expect(page.get_by_text("This tag changed. Refresh the registry")).to_be_visible()
    assert sent == ['"sha256:0"'], sent
    page.unroute(images)

    # A late answer doesn't replace the image that the user chose after it.
    waiting = []
    page.route(images, waiting.append)
    tag.select_option("latest")
    page.get_by_role("button", name="b/two").click()
    until(page, lambda: len(waiting) >= 2)
    late, newest = waiting
    newest.fulfill(json={"digest": "sha256:new", "canDelete": False, "variants": [layers("linux/amd64", 1)]})
    expect(page.get_by_text("sha256:new", exact=True)).to_be_visible()
    late.fulfill(json={"digest": "sha256:late", "canDelete": True, "variants": platforms})
    page.wait_for_timeout(100)
    expect(page.get_by_text("sha256:new", exact=True)).to_be_visible()
    expect(button("Delete tag")).to_be_hidden()
    page.unroute(images)

    # Failures leave the page usable.
    page.route(images, answer(403, {}))
    page.get_by_role("button", name="a/one").click()
    expect(page.get_by_text("does not have permission for this repository action")).to_be_visible()
    page.unroute(catalog)
    page.route(catalog, answer(500, {}))
    button("Refresh repositories").click()
    expect(page.get_by_text("The registry returned HTTP 500.")).to_be_visible()
    page.evaluate("() => { navigator.clipboard.writeText = () => Promise.reject(new Error('denied')); }")
    button("Copy pull command").click()
    expect(page.get_by_text("Clipboard unavailable. Select the command to copy it.")).to_be_visible()
    page.evaluate("() => { delete navigator.clipboard.writeText; }")

    # Signing out leaves nothing on the page.
    page.get_by_role("searchbox", name="Search repositories").fill("one")
    button("Sign out").click()
    expect(page.get_by_label("Password")).to_have_value("")
    expect(page.locator("#repositories li")).to_have_count(0)
    page.unroute(images)
    page.unroute(catalog)


def smoke(binary, chromium, screenshot):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        registry = root / "registry"
        source = root / "source"

        def bocker(home, *arguments, data=None):
            return subprocess.run(
                [binary, *arguments],
                env={**os.environ, "BOCKER_HOME": str(home), "BOCKER_CREDENTIAL_STORE": "file"},
                input=data,
                text=True,
                capture_output=True,
                check=True,
                timeout=30,
            ).stdout

        bocker(registry, "registry", "user", "add", "builder", "--password-stdin",
               data="browser-fixture-password\n")
        bocker(registry, "registry", "user", "add", "reader", "--password-stdin",
               data="browser-fixture-password\n")
        bocker(registry, "registry", "user", "grant", "reader", "team/dashboard", "--role", "read")
        with subprocess.Popen(
            [binary, "registry", "serve"],
            env={**os.environ, "BOCKER_HOME": str(registry), "BOCKER_REGISTRY_PORT": "0"},
            text=True,
            stdout=subprocess.PIPE,
        ) as server:
            try:
                url = server.stdout.readline().split()[-1]
                host = urlsplit(url).netloc
                context = root / "context"
                context.mkdir()
                (context / "Dockerfile").write_text(
                    "FROM scratch\nCOPY payload /payload\nCMD [\"/payload\"]\nLABEL tier=integration\n"
                )
                (context / "payload").write_text("Registry dashboard test")
                reference = f"{host}/team/dashboard:v1"
                bocker(source, "build", "-t", reference, str(context))
                bocker(source, "login", "--insecure-registry", "-u", "builder",
                       "--password-stdin", host, data="browser-fixture-password\n")
                digest = bocker(source, "push", "--insecure-registry", reference).split("(")[-1].strip(")\n")

                with sync_playwright() as playwright:
                    browser = playwright.chromium.launch(executable_path=chromium)
                    browser_context = browser.new_context(permissions=["clipboard-read", "clipboard-write"])
                    page = browser_context.new_page()
                    page.goto(url)
                    expect(page.get_by_role("heading", name="Bocker Registry")).to_be_visible()
                    check_themes(page)
                    check_contrast(page, None)

                    def sign_in(username):
                        page.get_by_label("Username").fill(username)
                        page.get_by_label("Password").fill("browser-fixture-password")
                        page.get_by_role("button", name="Sign in").click()

                    sign_in("reader")
                    expect(page.get_by_text(digest, exact=True)).to_be_visible()
                    expect(page.get_by_role("button", name="Delete tag")).to_be_hidden()
                    check_answers(page, host, sign_in)
                    sign_in("builder")
                    expect(page.get_by_role("heading", name="team/dashboard")).to_be_visible()
                    expect(page.get_by_label("Tag", exact=True)).to_have_value("v1")
                    expect(page.get_by_text(digest, exact=True)).to_be_visible()
                    expect(page.get_by_text("integration", exact=True)).to_be_visible()
                    page.get_by_role("button", name="Copy pull command").click()
                    expect(page.get_by_text("Pull command copied.", exact=True)).to_be_visible()
                    assert page.evaluate("navigator.clipboard.readText()") == (
                        f"bocker pull --insecure-registry {reference}"
                    )
                    search = page.get_by_role("searchbox", name="Search repositories")
                    search.fill("no-match")
                    expect(page.get_by_text("No matching repositories")).to_be_visible()
                    search.fill("dashboard")
                    expect(page.get_by_role("button", name="team/dashboard")).to_be_visible()
                    check_contrast(page, screenshot)
                    page.set_viewport_size({"width": 390, "height": 844})
                    expect(page.get_by_role("heading", name="team/dashboard")).to_be_visible()
                    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
                    delete = page.get_by_role("button", name="Delete tag", exact=True)
                    delete.click()
                    confirmation = page.get_by_role("dialog", name="Delete tag?")
                    expect(confirmation.get_by_text("team/dashboard:v1", exact=True)).to_be_visible()
                    confirmation.get_by_role("button", name="Cancel").click()
                    expect(page.get_by_label("Tag", exact=True)).to_have_value("v1")
                    delete.click()
                    confirmation.get_by_role("button", name="Delete tag").click()
                    expect(page.get_by_text("Deleted tag team/dashboard:v1.", exact=True)).to_be_visible()
                    expect(page.get_by_role("heading", name="No images yet")).to_be_visible()
                    page.get_by_role("button", name="Sign out").click()
                    expect(page.get_by_role("button", name="Sign in")).to_be_visible()
                    browser.close()
            finally:
                server.terminate()

        preview = bocker(registry, "registry", "gc", "--dry-run")
        assert preview.startswith("Would remove ") and "0 blobs (0 bytes)" not in preview
        assert bocker(registry, "registry", "gc") == preview.replace("Would remove", "Removed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary")
    parser.add_argument("chromium")
    parser.add_argument("--screenshot")
    args = parser.parse_args()
    smoke(str(Path(args.binary).resolve()), args.chromium, args.screenshot)
    print("Bocker registry dashboard browser check passed")
