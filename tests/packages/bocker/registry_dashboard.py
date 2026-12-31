"""Browser smoke test. Pass the Bocker binary and a Chromium executable."""

import argparse
import os
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright

from themes import show_theme


def check_themes(page):
    """The gear holds the choice, and the button switches at once."""
    root = page.locator("html")
    page.emulate_media(color_scheme="dark")
    expect(root).to_have_attribute("data-theme", "dark")
    page.emulate_media(color_scheme="light")
    expect(root).to_have_attribute("data-theme", "light")

    page.get_by_role("button", name="Switch to the dark theme").click()
    expect(root).to_have_attribute("data-theme", "dark")
    page.reload()  # Before the sign-in: the page forgets that on a reload.
    expect(root).to_have_attribute("data-theme", "dark")

    # Another open tab follows.
    tab = page.context.new_page()
    tab.emulate_media(color_scheme="light")
    tab.goto(page.url)
    expect(tab.locator("html")).to_have_attribute("data-theme", "dark")
    page.evaluate("document.addEventListener('bocker-theme', (event) => { window.changed = event.detail; })")
    tab.get_by_role("button", name="Switch to the light theme").click()
    expect(root).to_have_attribute("data-theme", "light")
    assert page.evaluate("window.changed") == "light"
    tab.get_by_role("button", name="Switch to the dark theme").click()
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


def check_contrast(page, screenshot):
    """Text is readable in both themes (WCAG AA)."""
    for theme in ("dark", "light"):
        show_theme(page, theme)
        if screenshot:
            path = Path(screenshot)
            page.screenshot(path=path.with_stem(f"{path.stem}-{theme}"), full_page=True)


def smoke(binary, chromium, screenshot):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        registry = root / "registry"
        source = root / "source"

        def bocker(home, *arguments, data=None):
            return subprocess.run(
                [binary, *arguments],
                env={**os.environ, "BOCKER_HOME": str(home)},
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
                    page.get_by_role("button", name="Sign out").click()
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
