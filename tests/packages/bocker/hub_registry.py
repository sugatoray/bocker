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

from desktop_ui import readable
from themes import LOOKS, show_theme, still, until

PASSWORD = "browser-fixture-password"
# A label comes from whoever built the image.
ACCENTS = "pässwörd-für-tests"
NEW_PASSWORD = "a new pässword: with a colon"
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
    until(page, lambda: len(waiting) >= 3)
    page.wait_for_timeout(200)  # And no fourth.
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


def check_eye(page, button, field):
    """The eye in a password field: closed while the password is hidden, and open while it shows."""
    eye = page.locator(".gate-eye:visible")
    shape = lambda: eye.locator("path").get_attribute("d")
    value = field.input_value()
    expect(field).to_have_attribute("type", "password")
    closed = shape()
    inside, around = eye.bounding_box(), field.bounding_box()
    assert inside["x"] + inside["width"] <= around["x"] + around["width"], (inside, around)
    assert around["y"] <= inside["y"] and inside["y"] + inside["height"] <= around["y"] + around["height"], (inside, around)
    assert min(inside["width"], inside["height"]) >= 32, inside
    button("Show password").click()
    expect(field).to_have_attribute("type", "text")
    assert shape() != closed
    button("Hide password").press("Enter")
    expect(field).to_have_attribute("type", "password")
    assert shape() == closed
    expect(field).to_have_value(value)


def same_card(page, heights=True):
    """The card has one size in every theme, with its title inside, on a wide and on a narrow page.

    Its longer texts need more lines in the wider letters of Panes: leave those heights out.
    """
    wide = page.viewport_size
    for size in (wide, {"width": 390, "height": 800}):
        page.set_viewport_size(size)
        found = {}
        for look in LOOKS:
            page.evaluate("look => { document.documentElement.dataset.look = look; }", look)
            still(page)
            card, title = (page.locator(place).bounding_box() for place in (".gate-card", ".gate h1"))
            parts = page.locator(".gate-main > :visible, .gate-main form > :visible").evaluate_all(
                """(parts, top) => parts.map((part) => {
                  const box = part.getBoundingClientRect();
                  return [Math.round(box.y - top), Math.round(box.height)];
                })""", card["y"])
            assert card["x"] < title["x"] and card["y"] < title["y"] < card["y"] + card["height"], (look, card, title)
            assert card["x"] >= 0 and page.evaluate("document.documentElement.scrollWidth <= innerWidth"), (look, card)
            found[look] = [round(card["width"]), *([round(card["height"]), parts] if heights else [])]
        assert len({str(size) for size in found.values()}) == 1, found
    page.evaluate("document.documentElement.dataset.look = 'lightsout'")
    page.set_viewport_size(wide)


def check_sign_in(page, button, heading, address, screenshots):
    """The card that signs in: its help, where that is, and a new password."""
    username, password = page.get_by_label("Username", exact=True), page.get_by_label("Password", exact=True)
    steps = page.get_by_role("region", name="How to add an account")
    help_button = button("How to add an account")
    fits = lambda: page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    box = lambda locator: locator.bounding_box()

    # A card in the middle of the page, with the registry's address and one wide button.
    expect(username).to_be_focused()
    expect(page.get_by_text(f"{address}, on this computer")).to_be_visible()
    card, main = page.locator(".gate-card"), box(page.get_by_role("main"))
    middle = lambda part: part["x"] + part["width"] / 2
    assert abs(middle(box(card)) - middle(main)) < 12, (box(card), main)
    assert abs(box(button("Sign in"))["width"] - box(username)["width"]) < 2
    # One line around the field in use, on its own edge.
    assert page.evaluate("getComputedStyle(document.activeElement).outlineOffset") == "-2px"
    readable(page, screenshots, "sign-in-card")
    same_card(page)

    # The help opens beside the form, which keeps what the user typed. Its
    # button or Escape closes it.
    expect(steps).to_be_hidden()
    expect(help_button).to_have_attribute("aria-expanded", "false")
    username.fill("builder")
    before = box(card)
    help_button.click()
    expect(steps).to_be_visible()
    expect(button("Hide the steps")).to_have_attribute("aria-expanded", "true")
    still(page)
    assert box(steps)["x"] >= box(username)["x"] + box(username)["width"], (box(steps), box(username))
    assert abs(box(card)["y"] - before["y"]) < 2 and abs(box(card)["height"] - before["height"]) < 2, (before, box(card))
    steps.get_by_role("button", name="Copy").click()
    expect(steps.get_by_role("button", name="Copied")).to_be_visible()
    assert page.evaluate("navigator.clipboard.readText()") == "bocker registry user add NAME --password-stdin"
    readable(page, screenshots, "sign-in-help")
    steps.get_by_role("button", name="Copied").press("Escape")
    expect(steps).to_be_hidden()
    expect(help_button).to_be_focused()
    expect(username).to_have_value("builder")

    # The settings move the help, at once, and the browser remembers it.
    settings = page.get_by_role("dialog", name="Settings")
    place = lambda name: settings.get_by_role("group", name="Help on the sign-in page").get_by_role("radio", name=name)
    form = box(username)
    for name, label in (("In the corner of the card", "How to add an account"), ("At the top of the page", "Help")):
        button("Settings").click()
        place(name).check()
        button("Done").click()
        expect(username).to_have_value("builder")
        opener = button(label)
        assert box(opener)["y"] < form["y"], (name, box(opener))
        for look in LOOKS:
            page.evaluate("look => { document.documentElement.dataset.look = look; }", look)
            opener.click()
            expect(steps).to_be_visible()
            still(page)
            assert fits(), (name, look)
            one, two = box(opener), box(page.get_by_role("heading", name="First time here?"))
            apart = one["y"] + one["height"] <= two["y"] or one["x"] + one["width"] <= two["x"]
            assert apart, (name, look, one, two)
            opener.click()
            expect(steps).to_be_hidden()
        page.evaluate("document.documentElement.dataset.look = 'lightsout'")
    assert page.evaluate("localStorage.getItem('bocker-help')") == "beside"
    button("Settings").click()
    expect(place("At the top of the page")).to_be_checked()
    place("Under the button").check()
    button("Done").click()
    expect(help_button).to_be_visible()

    # On a phone the steps are below the form.
    page.set_viewport_size({"width": 390, "height": 844})
    help_button.click()
    expect(steps).to_be_visible()
    still(page)
    assert fits() and box(steps)["y"] > box(username)["y"] + box(username)["height"]
    page.keyboard.press("Escape")
    page.set_viewport_size({"width": 1280, "height": 860})

    # A forgotten password: the same card sets a new one. Escape goes back.
    forgot = page.get_by_role("button", name="Forgot it?")
    fresh = page.get_by_label("New password", exact=True)
    password.fill("a guess")
    check_eye(page, button, password)
    # A sign-in hides the password again, also one that fails.
    button("Show password").click()
    password.press("Enter")
    expect(page.get_by_text("did not accept this username and password")).to_be_visible()
    expect(password).to_have_attribute("type", "password")
    password.press("Tab")
    expect(button("Show password")).to_be_focused()
    page.keyboard.press("Tab")
    expect(forgot).to_be_focused()
    forgot.press("Enter")
    expect(heading("Set a new password")).to_be_visible()
    expect(username).to_have_value("builder")
    expect(fresh).to_be_focused()
    expect(help_button).to_be_hidden()
    readable(page, screenshots, "new-password")
    fresh.press("Escape")
    expect(heading("Sign in to your registry")).to_be_visible()
    expect(password).to_be_focused()
    forgot.click()

    # A name that is not there makes no account.
    username.fill("bulider")
    fresh.fill(NEW_PASSWORD)
    check_eye(page, button, fresh)
    same_card(page)
    button("Save and sign in").click()
    expect(page.get_by_role("alert")).to_have_text("There is no account called “bulider” on this computer. Check the name.")
    username.fill("builder")
    button("Save and sign in").click()
    expect(page.get_by_text(f"{address}, signed in as builder")).to_be_visible()
    button("Sign out").click()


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
        homes = {name: {**env, "BOCKER_HOME": str(root / name), "BOCKER_CREDENTIAL_STORE": "file"} for name in ("registry", "page")}

        def bocker(home, *arguments, data=None):
            run = subprocess.run(
                [binary, *arguments], env=homes[home], input=data, text=True, capture_output=True, timeout=30
            )
            assert run.returncode == 0, run.stderr
            return run.stdout

        def serve(*options):
            server = subprocess.Popen(
                [binary, "registry", "serve", *options], env=homes["registry"], text=True, stdout=subprocess.PIPE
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
        # It shares the registry's data folder, as it does for a user.
        page_server = subprocess.Popen(
            [binary, "ui", "--no-open", "--port", "0"], env=homes["registry"], text=True, stdout=subprocess.PIPE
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
                    page.get_by_label("Password", exact=True).fill(password)
                    button("Sign in").click()

                page.goto(url)
                go("My registry")
                expect(heading("Your registry isn’t running")).to_be_visible()
                same_card(page, heights=False)
                shot("stopped")
                for line in ("bocker registry user add NAME --password-stdin", "bocker registry serve"):
                    expect(page.get_by_text(line, exact=True)).to_be_visible()
                readable(page, screenshots, "registry-stopped")
                registry = serve()
                button("Try again").click()
                shot("sign-in")
                check_sign_in(page, button, heading, address, screenshots)
                users = (root / "registry/registry/users.json").read_text()
                assert "bulider" not in users and "builder" in users, users
                sign_in("builder", PASSWORD)
                expect(page.get_by_text("did not accept this username and password")).to_be_visible()
                # The registry still runs, and another new password is as easy.
                bocker("registry", "registry", "user", "password", "builder", "--password-stdin", data=f"{PASSWORD}\n")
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

                # Over HTTPS, the page says so, and the commands need no option.
                bocker("registry", "registry", "https", "setup", "--no-trust")
                registry = serve("--https")
                button("Try again").click()
                expect(page.get_by_text(f"https://{address}, signed in as zoë")).to_be_visible()
                go("My registry")
                main.get_by_role("link", name="team/app").click()
                expect(page.get_by_text(f"bocker pull {address}/team/app:v2", exact=True)).to_be_visible()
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
