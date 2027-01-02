"""Click through docs/themes/mockup.html, the mockup of `bocker ui` with sample data."""

import argparse
from pathlib import Path
import re

from playwright.sync_api import expect, sync_playwright
from themes import LOOKS

MOCKUP = Path(__file__).resolve().parents[3] / "src/packages/bocker/docs/themes/mockup.html"


def check(page):
    errors = []
    requests = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.on("console", lambda message: message.type == "error" and errors.append(message.text))
    page.on("request", lambda request: request.url.startswith("http") and requests.append(request.url))
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    dialog = page.get_by_role("dialog")
    main = page.get_by_role("main")
    root = page.locator("html")
    go = lambda name: page.get_by_role("navigation").get_by_role("link", name=name).click()
    page.goto(MOCKUP.as_uri())
    expect(page.get_by_role("heading", name="Dashboard")).to_be_visible()

    # Every section has an answer.
    sections = {
        "Containers": "shop-web-1", "Images": "postgres:17-alpine", "Volumes": "shop_db-data", "Networks": "shop_default",
        "Explore": "Docker Official Image", "My registry": "Sign in", "Engine": "Alpine Linux", "Diagnostics": "Operating System: Alpine Linux", "VM shell": "Open a shell",
    }
    for name, text in sections.items():
        go(name)
        expect(main).to_contain_text(text)
        expect(main).not_to_contain_text("no answer")

    with page.context.expect_page() as opened:
        go("CLI reference")
    expect(opened.value.get_by_role("heading", level=1)).to_contain_text("bocker")
    opened.value.close()

    button("Open a shell").click()
    rows = page.locator(".xterm-rows")
    expect(rows).to_contain_text("type help")
    page.keyboard.type("bocker ps\r")
    expect(rows).to_contain_text("shop-api-1")
    button("End the shell").click()

    # Changes last until a reload.
    go("Containers")
    page.get_by_role("main").get_by_role("link", name="shop-web-1", exact=True).click()
    page.get_by_role("tab", name="Terminal").click()
    button("Open a shell").click()
    expect(page.locator(".xterm-rows")).to_contain_text("/ #")
    page.keyboard.type("whoami\n")
    expect(page.locator(".xterm-rows")).to_contain_text("root")
    button("End the shell").click()
    go("Volumes")
    button("Create a volume").click()
    dialog.get_by_label("Name").fill("cache")
    dialog.get_by_role("button", name="Create", exact=True).click()
    expect(button("Delete cache")).to_be_visible()
    go("Containers")
    expect(page.get_by_role("row", name="shop-web-1").locator(".usage")).to_contain_text(re.compile(r"\d%.* MB"))
    button("Stop shop-web-1").click()
    expect(button("Start shop-web-1")).to_be_visible()
    button("Delete notes").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(button("Delete notes")).to_have_count(0)
    button("Run a container").click()
    dialog.get_by_label("Image").fill("httpd:alpine")
    dialog.get_by_role("textbox", name="Name (optional)").fill("hello")
    dialog.get_by_role("button", name="Run", exact=True).click()
    expect(dialog).to_have_count(0, timeout=15000)
    go("Containers")
    page.get_by_role("link", name="shop-api-1").first.click()
    expect(page.get_by_role("log")).to_contain_text("200")
    go("Containers")
    expect(main.get_by_role("link", name="hello")).to_be_visible()

    go("My registry")
    page.get_by_label("Username").fill("me")
    button("How to add an account").click()
    expect(page.get_by_role("heading", name="First time here?")).to_be_visible()
    page.get_by_role("button", name="Forgot it?").click()
    page.get_by_label("New password", exact=True).fill("x")
    button("Save and sign in").click()
    page.get_by_role("link", name="shop/api").click()
    expect(main).to_contain_text("1.4.0")
    go("Explore")
    button("nginx").click()
    expect(main).to_contain_text("bocker pull nginx:latest")

    # The strip switches the theme, and can go away.
    strip = page.get_by_role("complementary", name="Mockup")
    for look in reversed(LOOKS):
        strip.locator(f"label:has([value={look}])").click()
        expect(root).to_have_attribute("data-look", look)
    # The amount of contrast leaves the switch alone, as in the real interface.
    button("Settings").click()
    dialog.get_by_role("slider", name="Amount of contrast").press("End")
    expect(dialog.get_by_role("switch", name="High contrast")).not_to_be_checked()
    expect(root).to_have_attribute("data-contrast", "normal")
    button("Done").click()
    button("Hide this strip").click()
    expect(strip).to_have_count(0)

    go("Dashboard")
    button("Stop the VM").click()
    dialog.get_by_role("button", name="Stop the VM").click()
    expect(button("Start the VM")).to_be_visible()
    page.set_viewport_size({"width": 390, "height": 844})
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    assert not errors, errors
    assert not requests, requests


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("chromium")
    options = parser.parse_args()
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=options.chromium)
        try:
            check(browser.new_page())
        finally:
            browser.close()
    print("The mockup works in the browser")
