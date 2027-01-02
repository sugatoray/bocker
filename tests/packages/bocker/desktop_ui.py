"""Browser check of `bocker ui`. Pass the Bocker binary and a Chromium executable,
or --webkit for the engine of Safari, which Playwright installs.

It runs the real server with a stand-in for the container runtime, as a user
other than root. The Bocker VM's screens get stand-in answers, since only
macOS and Windows have the VM.
"""

import argparse
from contextlib import contextmanager
import io
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import time
import traceback
from urllib.parse import parse_qs, urlsplit

from playwright.sync_api import Error, expect, sync_playwright

from themes import DIMS, FAINT_EDGES, LEVELS, LOOKS, SHOW_DIM, SHOW_LEVEL, SHOW_LOOK, check_brand, check_brightness, check_contrast_amount, check_contrast_switch, check_looks, still, until

# The names of the checks that failed. A full CI run takes long, so the checks that
# don't need each other all run, and the script fails at the end.
FAILED = []


@contextmanager
def report(name):
    try:
        yield
    except (AssertionError, Error):
        FAILED.append(name)
        print(f"\nFAILED: {name}\n{traceback.format_exc()}", flush=True)


def finish():
    assert not FAILED, f"{len(FAILED)} checks failed: {', '.join(FAILED)}"


# Enough of youki to start, stop and delete containers. The command runs on
# the host until the container is killed.
RUNTIME = """#!/bin/sh
set -eu
RUN_PROCESS='import json, os, sys
p = json.load(open(sys.argv[1]))["process"]
os.execve("/bin/sh", p["args"], {"PATH": "/usr/bin:/bin"})'
RUN_EXEC='import json, os, sys
p = json.load(open(sys.argv[1]))
os.execve(p["args"][0], p["args"], dict(e.split("=", 1) for e in p["env"]))'
root=$2
shift 2
if [ "$1" = "--log" ]; then shift 4; fi
command=$1
shift
case "$command" in
  state) /bin/cat "$root/$1/state" ;;
  kill) printf '{"status":"stopped"}\\n' > "$root/$1/state" ;;
  delete) /bin/rm -rf "$root/$1" ;;
  run)
    pid_file= bundle= previous=
    for name in "$@"; do
      case "$previous" in --pid-file) pid_file=$name ;; --bundle) bundle=$name ;; esac
      previous=$name
    done
    /bin/mkdir -p "$root/$name"
    printf '{"status":"running"}\\n' > "$root/$name/state"
    if [ -n "$pid_file" ]; then printf '%s\\n' "$$" > "$pid_file"; fi
    /usr/bin/python3 -c "$RUN_PROCESS" "$bundle/config.json" || true
    while [ -f "$root/$name/state" ] && [ "$(/bin/cat "$root/$name/state")" != '{"status":"stopped"}' ]; do
      /bin/sleep 0.05
    done ;;
  exec) exec /usr/bin/python3 -c "$RUN_EXEC" "$2" ;;
esac
"""
# Enough of wsl.exe for a running VM, whose agent runs commands on the host.
WSL = """#!/bin/sh
case "$*" in
  --list*) echo bocker ;;
  *wsl-agent) unset BOCKER_MACHINE_DRIVER; cd "$HOME"; exec BINARY guest-agent --stdio ;;
  *) exit 1 ;;
esac
"""
# What a hostile image could print, or put in its settings.
MARKUP = "<img src=x onerror='window.hacked=1'>"
COMMAND = ["/bin/sh", "-c", f'printf "\\033[32mready\\033[0m\\n"; echo "{MARKUP}"']


def check(source, launch, screenshots):
    # Bocker runs youki from its own folder.
    with tempfile.TemporaryDirectory(dir=source.parent) as tools, tempfile.TemporaryDirectory() as directory:
        binary = Path(tools) / "bocker"
        os.link(source, binary)
        runtime = Path(tools) / "youki"
        runtime.write_text(RUNTIME)
        runtime.chmod(0o700)
        root = Path(directory).resolve()
        user = root / "user"
        (user / "projects" / "site").mkdir(parents=True)
        env = {**os.environ, "BOCKER_HOME": str(root / "store"), "HOME": str(user)}
        for name in ("BOCKER_HOST", "BOCKER_MACHINE_DRIVER"):
            env.pop(name, None)

        def bocker(*arguments):
            run = subprocess.run(
                [binary, *arguments], env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30
            )
            assert run.returncode == 0, run.stderr

        archive = root / "rootfs.tar"
        with tarfile.open(archive, "w") as tar:
            tar.addfile(tarfile.TarInfo("empty"), io.BytesIO())
        changes = [f"CMD {json.dumps(COMMAND)}", "EXPOSE 8080", f'ENV GREETING="{MARKUP}"']
        bocker("import", *(part for change in changes for part in ("--change", change)), str(archive), "local/web:v1")
        bocker("volume", "create", "data")
        bocker("network", "create", "shop")
        with subprocess.Popen(
            [binary, "ui", "--no-open", "--port", "0"], env=env, text=True, stdout=subprocess.PIPE
        ) as server:
            try:
                address = re.search(r"http://\S+", server.stdout.readline())[0]
                with sync_playwright() as playwright:
                    browser = launch(playwright)
                    page = browser.new_page(viewport={"width": 1280, "height": 860}, device_scale_factor=2)
                    problems = []
                    page.on("pageerror", lambda error: problems.append(str(error)))
                    page.on("console", lambda line: problems.append(line.text) if "Security" in line.text else None)
                    walk(page, address, bocker, user, screenshots)
                    assert not problems, problems
                    assert page.evaluate("window.hacked") is None
                    browser.close()
            finally:
                server.kill()
                bocker("rm", "--force", "web") if (root / "store/containers/web").exists() else None


def check_shell(source, launch, screenshots):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        (root / "projects").mkdir()
        wsl = root / "wsl"
        wsl.write_text(WSL.replace("BINARY", str(source)))
        wsl.chmod(0o700)
        env = {**os.environ, "BOCKER_HOME": str(root / "store"), "HOME": str(root)}
        env |= {"BOCKER_MACHINE_DRIVER": "wsl", "BOCKER_WSL_PATH": str(wsl)}
        env.pop("BOCKER_HOST", None)
        command = [source, "ui", "--no-open", "--port", "0"]
        with subprocess.Popen(command, env=env, text=True, stdout=subprocess.PIPE) as server:
            try:
                address = re.search(r"http://\S+", server.stdout.readline())[0]
                with sync_playwright() as playwright:
                    browser = launch(playwright)
                    page = browser.new_page(viewport={"width": 1280, "height": 860}, device_scale_factor=2)
                    problems = []
                    page.on("pageerror", lambda error: problems.append(str(error)))
                    page.on("console", lambda line: problems.append(line.text) if "Security" in line.text else None)
                    # Chromium has no "pageerror" for some of these, such as a loop of size changes.
                    page.add_init_script("window.problems = []; addEventListener('error', (event) => problems.push(event.message))")
                    page.goto(address)
                    walk_shell(page, root / "store", screenshots)
                    problems += page.evaluate("problems")
                    assert not problems, problems
                    browser.close()
            finally:
                server.kill()


def light(color):
    """How light a color is, as WCAG measures it."""
    parts = [float(part) for part in re.findall(r"[\d.]+", color)[:3]]
    parts = [part if color.startswith("color(") else part / 255 for part in parts]
    parts = [part / 12.92 if part <= 0.04045 else ((part + 0.055) / 1.055) ** 2.4 for part in parts]
    return sum(part * share for part, share in zip(parts, (0.2126, 0.7152, 0.0722), strict=True))


def contrast(one, other):
    dark, bright = sorted((light(one), light(other)))
    return (bright + 0.05) / (dark + 0.05)


# The colors of the card around the shell, and of each text in the terminal.
SHELL_COLORS = """() => {
  const css = (item, name) => getComputedStyle(item)[name];
  const card = document.querySelector('.console');
  const probe = document.body.appendChild(Object.assign(document.createElement('i'), { className: 'panel' }));
  const panel = css(probe, 'backgroundColor');
  probe.remove();
  return {
    panel,
    card: css(card, 'backgroundColor'),
    terminal: [...card.querySelectorAll('.xterm, .xterm *')].map((item) => css(item, 'backgroundColor')),
    line: css(card.querySelector('.shell-bar'), 'borderBottomColor'),
    bar: [...card.querySelectorAll('.shell-bar *')].filter((item) => item.checkVisibility()).map((item) => css(item, 'color')),
    texts: [...card.querySelectorAll('.xterm-rows span')].filter((item) => item.textContent.trim() && !item.matches('.xterm-cursor')).map((item) => css(item, 'color')),
  };
}"""


def check_shell_look(page, screenshots):
    """The shell has the colors of the theme on show, and follows each change at once."""
    menu = page.get_by_role("combobox", name="Terminal theme")
    settled = lambda: page.evaluate("() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, 30))))")
    codes = "31 32 33 34 35 36 37 90 91 92 93 94 95 96 97 '38;5;227' '38;2;40;40;40'"
    page.keyboard.type(f"clear; for i in {codes}; do printf \"\\033[${{i}}mc${{i}}\\033[0m \"; done; echo")
    page.keyboard.press("Enter")
    expect(page.locator(".xterm-rows")).to_contain_text("c38;2;40;40;40")
    # It fits the window, with the bar on top.
    for size in ((1280, 720), (1440, 900)):
        page.set_viewport_size(dict(zip(("width", "height"), size, strict=True)))
        settled()
        until(page, lambda: page.evaluate("document.documentElement.scrollHeight <= innerHeight"))
        box = page.locator(".console").bounding_box()
        assert page.evaluate("document.documentElement.scrollHeight <= innerHeight"), size
        assert box["y"] + box["height"] <= size[1], (size, box)
        assert box["height"] > size[1] * 0.55, (size, box)
    save = "(values) => { for (const [key, value] of Object.entries(values)) localStorage.setItem(key, value); dispatchEvent(new StorageEvent('storage', { key: null })); }"
    # The list of sections is no reason to scroll the page, in any theme, and its last link stays in reach.
    page.set_viewport_size({"width": 1280, "height": 720})
    last = page.get_by_role("navigation").get_by_role("link", name="CLI reference")
    for look in LOOKS:
        page.evaluate(save, {"bocker-look": look})
        for name in ("Fold the menu", "Unfold the menu"):
            settled()
            assert until(page, lambda: page.evaluate("document.documentElement.scrollHeight <= innerHeight")), (look, name)
            last.scroll_into_view_if_needed()
            expect(last).to_be_in_viewport(ratio=0.9)
            page.get_by_role("button", name=name).click()
    page.evaluate(save, {"bocker-look": "lightsout"})
    page.set_viewport_size({"width": 1280, "height": 860})
    for name in ("Always dark", "Match the app"):
        menu.select_option(name)
        always_dark = name.endswith("dark")
        cards = {}
        for theme in ("light", "dark"):
            for look in LOOKS:
                for brightness, state in (("100", "normal"), ("0", "normal"), ("100", "high"), ("0", "high")):
                    page.evaluate(save, {"bocker-theme": theme, "bocker-look": look, "bocker-brightness": brightness, "bocker-contrast": state})
                    where = (name, theme, look, brightness, state)
                    least = 7 if state == "high" else 4.5
                    # The terminal draws its rows again a little after the page has its new colors.
                    for _ in range(40):
                        settled()
                        seen = page.evaluate(SHELL_COLORS)
                        grounded = any(abs(light(color) - light(seen["card"])) < 0.005 for color in seen["terminal"] if "rgba" not in color)
                        faint = [color for color in seen["bar"] + seen["texts"] if contrast(color, seen["card"]) < least - 0.05]
                        if grounded and len(seen["texts"]) >= 17 and not faint:
                            break
                    assert grounded, (where, seen["card"])
                    assert len(seen["texts"]) >= 17 and not faint, (where, seen["card"], faint)
                    if state == "high":
                        assert contrast(seen["line"], seen["card"]) >= 3, (where, seen)
                    if always_dark:
                        assert light(seen["card"]) < 0.03, (where, seen["card"])
                        cards.setdefault(look, set()).add(seen["card"])
                    else:
                        assert seen["card"] == seen["panel"], (where, seen)
                if screenshots:
                    page.screenshot(path=screenshots / f"shell-{look}-{theme}{'-always-dark' if always_dark else ''}.png")
        # Always dark has the dark color of each theme, also on a light page that is dimmed.
        assert all(len(colors) == 1 for colors in cards.values()), cards
        assert not always_dark or len(set().union(*cards.values())) == 3, cards
    # A theme of the user's own starts with colors that are easy to read, also on a dim page.
    page.evaluate(save, {"bocker-theme": "light", "bocker-look": "lightsout", "bocker-brightness": "0", "bocker-contrast": "normal"})
    page.get_by_role("button", name="Customize…", exact=True).click()
    own = page.get_by_role("dialog").locator("input[type=color]").evaluate_all("items => items.map((item) => [item.labels[0].textContent, item.value])")
    rgb = lambda color: f"rgb({int(color[1:3], 16)}, {int(color[3:5], 16)}, {int(color[5:], 16)})"
    ground = rgb(dict(own)["Background"])
    faint = [name for name, color in own if name not in ("Background", "Text under the cursor", "Selection", "Black") and contrast(rgb(color), ground) < 4.5]
    assert len(own) == 21 and not faint, faint
    page.get_by_role("button", name="Cancel").click()
    page.evaluate("localStorage.clear(); dispatchEvent(new StorageEvent('storage', { key: null }))")
    page.locator(".vm-shell textarea").focus()
    page.keyboard.type(r"clear; printf '\033[32mgreen\033[0m\n'")
    page.keyboard.press("Enter")
    expect(page.locator(".xterm-rows").get_by_text("green", exact=True)).to_be_visible()


def walk_shell(page, store, screenshots):
    go = lambda name: page.get_by_role("navigation").get_by_role("link", name=name).click()
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    question = page.get_by_role("dialog", name="Open a shell in the VM?")
    rows = page.locator(".xterm-rows")
    menu = page.get_by_role("combobox", name="Terminal theme")

    def enter(text):
        page.keyboard.type(text)
        page.keyboard.press("Enter")

    # The shell reaches the user's files, so it asks first.
    go("VM shell")
    button("Open a shell").click()
    expect(question.get_by_text("Commands in the shell can")).to_be_visible()
    if screenshots:
        page.screenshot(path=screenshots / "shell-question.png")
    question.get_by_role("button", name="Cancel").click()
    expect(button("Open a shell")).to_be_enabled()
    expect(rows).to_have_count(0)
    button("Open a shell").click()
    question.get_by_role("button", name="Open the shell").click()
    expect(rows).to_be_visible()

    # Typed keys arrive in order, and the answer comes back with its colours.
    enter("PS1='bocker:~$ '; clear")
    enter("echo $((40 + 2)) the quick brown fox jumps over the lazy dog")
    expect(rows).to_contain_text("42 the quick brown fox jumps over the lazy dog")
    enter(r"printf '\033[38;2;255;80;0mora\033[0m\033[32mgreen\033[0m\n'; ls")
    # A redraw replaces the elements of a row, and a replaced element has no color.
    # So nothing keeps an element between two steps, and each check can try again.
    has_colour = lambda text, color: expect(rows.get_by_text(text, exact=True)).to_have_css("color", color)
    has_background = lambda color: expect(page.locator(".console")).to_have_css("background-color", color)
    colour = lambda text: rows.evaluate("""(rows, text) => {
      const item = [...rows.querySelectorAll('span')].find((span) => span.textContent === text);
      return item && getComputedStyle(item).color;
    }""", text)
    # The theme is the app's. A color that is too faint for its background gets stronger.
    has_colour("green", "rgb(44, 122, 44)")
    strong = lambda: (seen := colour("ora")) and light(seen) < light("rgb(255, 80, 0)")
    assert until(page, strong), colour("ora")
    expect(rows).to_contain_text("projects")
    if screenshots:
        page.screenshot(path=screenshots / "shell.png")

    failed = len(FAILED)
    with report("check_shell_look"):
        check_shell_look(page, screenshots)
    if len(FAILED) > failed:
        # A reload would end the shell, so only the look goes back.
        page.keyboard.press("Escape")
        page.set_viewport_size({"width": 1280, "height": 860})
        menu.select_option("Match the app")
        page.evaluate("localStorage.clear(); dispatchEvent(new StorageEvent('storage', { key: null }))")
        page.locator(".vm-shell textarea").focus()
        enter(r"clear; printf '\033[32mgreen\033[0m\n'")

    # A quick pick changes the open terminal and goes into the user's file.
    file = store / "terminal.json"
    menu.select_option("Solarized light")
    has_background("rgb(253, 246, 227)")
    has_colour("green", "rgb(133, 153, 0)")
    assert json.loads(file.read_text()) == {"theme": "Solarized light"}

    # A theme of the user's own, from the dialog.
    readable(page, screenshots, "shell")
    button("Customize…").click()
    dialog = page.get_by_role("dialog", name="Your own theme")
    readable(page, screenshots, "theme")
    dialog.get_by_label("Name").fill("Nord")
    dialog.get_by_label("Background").fill("#102030")
    dialog.get_by_label("Green", exact=True).fill("#00ff7f")
    dialog.get_by_label("Font size").fill("17")
    if screenshots:
        page.screenshot(path=screenshots / "theme.png")
    dialog.get_by_role("button", name="Save and use").click()
    expect(dialog.get_by_role("alert")).to_contain_text("built-in theme")
    dialog.get_by_label("Name").fill("Mine")
    dialog.get_by_role("button", name="Save and use").click()
    expect(menu).to_have_value("Mine")
    has_background("rgb(16, 32, 48)")
    has_colour("green", "rgb(0, 255, 127)")
    saved = json.loads(file.read_text())
    assert (saved["fontSize"], saved["themes"]["Mine"]["background"]) == (17, "#102030"), saved
    if screenshots:
        page.screenshot(path=screenshots / "shell-own-theme.png")

    # Cancel changes nothing, and Delete goes back to the first theme.
    button("Customize…").click()
    dialog.get_by_label("Red", exact=True).fill("#123456")
    dialog.get_by_role("combobox").select_option("Bar")
    dialog.get_by_role("button", name="Cancel").click()
    assert json.loads(file.read_text()) == saved
    button("Customize…").click()
    expect(dialog.get_by_label("Red", exact=True)).to_have_value(saved["themes"]["Mine"]["red"])
    dialog.get_by_role("button", name="Delete this theme").click()
    expect(menu).to_have_value("Match the app")
    expect(menu.get_by_role("option", name="Mine")).to_have_count(0)
    assert json.loads(file.read_text()) == {"fontSize": 17, "cursorStyle": "block"}

    # The settings have the terminal's themes too, and the open one follows.
    page.get_by_role("button", name="Settings").click()
    settings = page.get_by_role("dialog", name="Settings")
    settings.get_by_role("button", name="Dracula").click()
    expect(settings.get_by_role("button", name="Dracula")).to_have_attribute("aria-pressed", "true")
    readable(page, screenshots, "settings")
    settings.get_by_role("button", name="Done").click()
    expect(menu).to_have_value("Dracula")
    has_background("rgb(40, 42, 54)")

    # The page reads the file again when the user comes back to it.
    again = lambda: page.evaluate("dispatchEvent(new Event('focus'))")
    file.write_text('{"theme": "Night", "themes": {"Night": {"extends": "Nord", "background": "#000000"}}}')
    again()
    expect(menu).to_have_value("Night")
    has_background("rgb(0, 0, 0)")
    file.write_text('{"theme": ')
    again()
    expect(page.get_by_text("terminal.json has a mistake")).to_be_visible()
    # Wait for the refusal: a save that arrives after the unlink below would
    # write a new file with Nord in it.
    saved = lambda response: response.url.endswith("/api/terminal") and response.request.method == "POST"
    with page.expect_response(saved):
        menu.select_option("Nord")
    expect(page.get_by_text("terminal.json has a mistake")).to_be_visible()
    assert file.read_text() == '{"theme": ', "a file with a mistake stays as it is"
    file.unlink()
    again()
    expect(menu).to_have_value("Match the app")
    expect(page.get_by_text("has a mistake")).to_have_count(0)
    page.locator(".vm-shell textarea").focus()

    # A long paste arrives whole, and so does fast output.
    enter("cat > pasted")
    page.locator(".vm-shell textarea").evaluate("""(item) => {
      const clipboardData = new DataTransfer();
      clipboardData.setData('text/plain', `${'x'.repeat(99)}\\n`.repeat(400));
      item.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true }));
    }""")
    page.keyboard.press("Control+d")
    enter("clear; echo $(wc -c < pasted) by''tes; rm pasted")
    expect(rows).to_contain_text("40000 bytes", timeout=15000)
    enter("seq 30000; echo do''ne")
    expect(rows).to_contain_text("30000done", timeout=15000)

    # The browser asks before it closes a page with an open shell.
    questions = []

    def stay(question):
        questions.append(question.type)
        question.dismiss()

    page.on("dialog", stay)
    page.evaluate("setTimeout(() => location.reload())")
    until(page, lambda: questions)
    enter("clear; echo st''ayed")
    expect(rows).to_contain_text("stayed")
    assert questions == ["beforeunload"], questions
    page.remove_listener("dialog", stay)

    # It follows the size of the window, and stays while the user looks at
    # another section.
    page.set_viewport_size({"width": 800, "height": 700})
    enter("clear; [ $(stty size | cut -d ' ' -f 2) -lt 80 ] && echo nar''row")
    expect(rows).to_contain_text("narrow")
    go("Explore")
    expect(rows).to_have_count(0)
    go("VM shell")
    expect(rows).to_contain_text("narrow")
    enter("echo st''ill here")
    expect(rows).to_contain_text("still here")
    # The keyboard isn't trapped in the terminal.
    page.keyboard.press("Shift+Tab")
    expect(button("End the shell")).to_be_focused()

    # Another one asks no more.
    button("End the shell").click()
    expect(page.get_by_text("The shell has ended.")).to_be_visible()
    button("Open a shell").click()
    expect(button("End the shell")).to_be_visible()
    enter("exit")
    expect(page.get_by_text("The shell has ended.")).to_be_visible()
    page.set_viewport_size({"width": 390, "height": 844})
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")


# The name in the header is large and bold, so WCAG AA asks for 3 there, not 4.5.
# The text on the page that has too little contrast (WCAG AA) with what is
# behind it, and the boxes that are still white in the dark theme.
UNREADABLE = """(least = 4.5) => {
  // A mix of two colors comes as `color(srgb .1 .2 .3)`.
  const channels = (text) => (text.match(/[\\d.]+/g) ?? []).map((part, index) => part * (text.startsWith('color(') && index < 3 ? 255 : 1));
  const luminance = (colour) => {
    const [r, g, b] = colour.map((c) => (c / 255 <= .04045 ? c / 255 / 12.92 : ((c / 255 + .055) / 1.055) ** 2.4));
    return .2126 * r + .7152 * g + .0722 * b;
  };
  const behind = (element) => {
    for (let item = element; item; item = item.parentElement) {
      const [r, g, b, a = 1] = channels(getComputedStyle(item).backgroundColor);
      if (a === 1) return [r, g, b];
    }
    return [255, 255, 255];
  };
  const open = [...document.querySelectorAll('dialog[open]')].pop() ?? document.body;
  const problems = [];
  for (const element of open.querySelectorAll('*')) {
    if (!element.checkVisibility() || element.closest('.vm-shell, [aria-hidden], :disabled, noscript')) continue;
    const value = element.matches('input:not([role="switch"], [type="range"]), textarea, select');
    if (!value && ![...element.childNodes].some((child) => child.nodeType === 3 && child.data.trim())) continue;
    const [light, dark] = [channels(getComputedStyle(element).color).slice(0, 3), behind(element)]
      .map(luminance).sort((a, b) => b - a);
    const ratio = (light + .05) / (dark + .05);
    if (ratio < (element.closest('.brand-word') ? 3 : least)) problems.push(`${element.tagName}.${element.className} "${element.textContent.slice(0, 30)}" ${ratio.toFixed(1)}`);
    // The user may choose a light theme for the shell.
    if (document.documentElement.dataset.theme === 'dark' && !element.closest('.console') && luminance(behind(element)) > .85)
      problems.push(`${element.tagName}.${element.className} "${element.textContent.slice(0, 30)}" is on white`);
  }
  return problems;
}"""


def check_console(page, name):
    """Logs and commands have the color of a panel, as the shell does."""
    for theme in ("light", "dark"):
        for look in LOOKS:
            page.evaluate("([look, theme]) => Object.assign(document.documentElement.dataset, { look, theme })", [look, theme])
            log, panel = page.evaluate("""(name) => {
              const probe = document.body.appendChild(Object.assign(document.createElement('i'), { className: 'panel' }));
              const found = [document.querySelector(name), probe].map((item) => getComputedStyle(item).backgroundColor);
              probe.remove();
              return found;
            }""", name)
            assert log == panel, (look, theme, name, log, panel)
    page.evaluate("Object.assign(document.documentElement.dataset, { look: 'lightsout', theme: 'light' })")


def readable(page, screenshots, name):
    """Checks what the page shows now in every theme, and leaves it light, in Lights Out."""
    page.mouse.move(0, 0)  # A button under the pointer has its hover color.
    for theme in ("dark", "light"):
        page.emulate_media(color_scheme=theme)
        expect(page.locator("html")).to_have_attribute("data-theme", theme)
        for look in reversed(LOOKS):
            page.evaluate(SHOW_LOOK, look)
            for dim in DIMS if theme == "light" else (0,):
                page.evaluate(SHOW_DIM, dim)
                where = f"{name}, {look}, {theme}, dimmed by {dim}"
                for level in LEVELS:
                    page.evaluate(SHOW_LEVEL, level)
                    problems = page.evaluate(UNREADABLE)
                    assert not problems, f"{where}, contrast {level}: {problems}"
                # High contrast: text has 7 (WCAG AAA), and every line has 3, unless the user makes it softer.
                page.evaluate("document.documentElement.dataset.contrast = 'high'; document.dispatchEvent(new Event('bocker-colors'))")
                problems = []
                for level in LEVELS:
                    page.evaluate(SHOW_LEVEL, level)
                    problems += page.evaluate(UNREADABLE, 7 if level else 4.5) + page.evaluate(FAINT_EDGES, not level)
                page.evaluate("document.documentElement.dataset.contrast = 'normal'; document.dispatchEvent(new Event('bocker-colors'))")
                assert not problems, f"{where}, high contrast: {problems}"
            if screenshots:
                page.screenshot(path=screenshots / f"{look}-{theme}-{name}.png")


def check_theme(page):
    """Light, dark and system: the switch in the top bar, and the settings."""
    html = page.locator("html")
    top = page.get_by_role("banner")
    settings = page.get_by_role("dialog", name="Settings")
    choice = lambda name: settings.get_by_role("radio", name=name, exact=True)
    background = lambda: page.evaluate("getComputedStyle(document.documentElement).backgroundColor")

    # It follows the system until the user chooses.
    page.emulate_media(color_scheme="light")
    expect(html).to_have_attribute("data-theme", "light")
    light = background()
    page.emulate_media(color_scheme="dark")
    expect(html).to_have_attribute("data-theme", "dark")
    assert background() != light, light

    # One press switches it, and the choice outlasts the page.
    top.get_by_role("button", name="Switch to light colors").click()
    expect(html).to_have_attribute("data-theme", "light")
    page.reload()
    expect(top.get_by_role("button", name="Switch to dark colors")).to_be_visible()
    assert background() == light

    # The gear is the last thing at the top right, and has all three.
    gear = top.get_by_role("button", name="Settings")
    box = gear.bounding_box()
    assert box["x"] + box["width"] > page.viewport_size["width"] - 40 and box["y"] < 40, box
    gear.click()
    expect(choice("Light")).to_be_checked()
    choice("Dark").check()
    expect(html).to_have_attribute("data-theme", "dark")
    choice("Same as the system").check()
    page.emulate_media(color_scheme="light")
    expect(html).to_have_attribute("data-theme", "light")
    settings.get_by_role("button", name="Done").click()
    expect(settings).to_have_count(0)
    expect(gear).to_be_focused()
    saved = page.evaluate("JSON.stringify(localStorage)")
    for part in (check_brand, check_contrast_switch, check_contrast_amount, check_brightness, check_looks, check_contrast_parts):
        failed = len(FAILED)
        with report(part.__name__):
            part(page)
        if len(FAILED) > failed:  # The next one starts from the page as it was.
            page.emulate_media(color_scheme="light", contrast="no-preference", reduced_motion="no-preference")
            page.evaluate("saved => { localStorage.clear(); Object.assign(localStorage, JSON.parse(saved)); }", saved)
            page.reload()


def check_contrast_parts(page):
    """High contrast draws the edge of the list of sections, marks the choice with more than color, and outlines the main button."""
    parts = """() => {
      const style = (node, part) => getComputedStyle(node, part);
      const button = document.body.appendChild(Object.assign(document.createElement('button'), { className: 'button button-primary' }));
      const found = [
        style(document.querySelector('nav')).borderRightWidth,
        style(document.querySelector('nav a[aria-current="page"]'), '::after').width,
        style(button).borderTopColor !== 'rgba(0, 0, 0, 0)',
      ];
      button.remove();
      return found;
    }"""
    assert page.evaluate(parts) == ["0px", "auto", False]
    page.evaluate("document.documentElement.dataset.contrast = 'high'")
    assert page.evaluate(parts) == ["1px", "3px", True]
    page.evaluate("document.documentElement.dataset.contrast = 'normal'")


def walk(page, address, bocker, user, screenshots):
    shot = lambda name: page.screenshot(path=screenshots / f"{name}.png") if screenshots else None
    base = address.split("#")[0]
    go = lambda name: page.get_by_role("navigation").get_by_role("link", name=name).click()
    heading = lambda name: page.get_by_role("heading", name=name, exact=True)
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    dialog = page.get_by_role("dialog")

    page.goto(address)
    # It opens on the dashboard. This computer has no VM to start or stop.
    expect(heading("The engine is running")).to_be_visible()
    expect(page.get_by_role("link", name="0 of 0 containers running")).to_be_visible()
    expect(page.get_by_role("main").get_by_role("button")).to_have_count(0)
    # The code is gone from the address, and a reload stays signed in.
    assert page.url == f"{base}#dashboard", page.url
    page.reload()
    expect(heading("The engine is running")).to_be_visible()
    check_theme(page)
    readable(page, screenshots, "engine-running")
    go("Containers")
    expect(heading("No containers yet")).to_be_visible()

    # Run, with a folder chosen from the picker.
    go("Images")
    button("Run local/web:v1").click()
    expect(dialog.get_by_label("Port in the container")).to_have_value("8080")
    expect(dialog.get_by_text("gets none of your folders")).to_be_visible()
    dialog.get_by_label("Name (optional)").fill("web")
    dialog.get_by_role("button", name="Add a folder").click()
    dialog.get_by_role("button", name="Choose…").click()
    picker = page.get_by_role("dialog", name="Choose a folder")
    picker.get_by_role("button", name="projects").click()
    expect(picker.get_by_role("button", name="site")).to_be_visible()
    shot("folders")
    picker.get_by_role("button", name="Choose this folder").click()
    folder = dialog.get_by_label("Folder 1 on this computer")
    expect(folder).to_have_value(str(user / "projects"))
    dialog.get_by_label("Folder 1 in the container").fill("/data")
    shot("run")
    readable(page, screenshots, "run")
    # The whole home folder needs a yes of its own.
    folder.fill(str(user))
    dialog.get_by_role("button", name="Run", exact=True).click()
    question = page.get_by_role("dialog", name="Share your whole home folder?")
    expect(question).to_be_visible()
    shot("home-folder")
    question.get_by_role("button", name="Cancel").click()
    expect(dialog.get_by_role("button", name="Run", exact=True)).to_be_enabled()
    folder.fill(str(user / "projects"))
    dialog.get_by_role("button", name="Run", exact=True).click()
    expect(dialog).to_have_count(0)

    # The list follows changes made elsewhere.
    go("Containers")
    expect(page.get_by_text("1 running, 0 stopped")).to_be_visible()
    shot("containers")
    readable(page, screenshots, "containers")
    for name in ("Images", "Volumes", "Networks", "Engine", "Diagnostics"):
        go(name)
        expect(heading(name)).to_be_visible()
        expect(page.get_by_role("main").locator("table, dl, .report:not(:empty)").first).to_be_visible()
        readable(page, screenshots, name.lower())
    go("Dashboard")
    expect(page.get_by_role("link", name="1 of 1 container running")).to_be_visible()
    shot("dashboard")
    readable(page, screenshots, "dashboard")
    page.get_by_role("main").get_by_role("link", name="web", exact=True).click()
    expect(page.get_by_role("log")).to_contain_text("ready")
    go("Containers")
    bocker("stop", "--time", "0", "web")
    expect(page.get_by_text("0 running, 1 stopped")).to_be_visible()
    button("Start web").click()
    expect(page.get_by_text("1 running, 0 stopped")).to_be_visible()
    page.get_by_label("Filter containers").fill("nothing")
    expect(page.get_by_text("No container matches this filter.")).to_be_visible()
    page.get_by_label("Filter containers").fill("WEB")

    # The log and the details show markup as text.
    page.get_by_role("main").get_by_role("link", name="web", exact=True).click()
    log = page.get_by_role("log")
    expect(log).to_contain_text(MARKUP)
    assert log.inner_text().startswith("ready\n"), log.inner_text()
    shot("log")
    readable(page, screenshots, "log")
    # A terminal in the container. It stays open while the user looks elsewhere.
    page.get_by_role("tab", name="Terminal").click()
    button("Open a shell").click()
    rows = page.locator(".xterm-rows")
    expect(rows).to_be_visible()
    page.keyboard.type("PS1='web:/# '; clear; echo $((40 + 2)) $GREETING $(stty size | cut -d ' ' -f 1)\n")
    expect(rows).to_contain_text(f"42 {MARKUP}")
    shot("terminal")
    readable(page, screenshots, "terminal")
    page.get_by_role("tab", name="Log").click()
    expect(rows).to_have_count(0)
    go("Images")
    go("Containers")
    page.get_by_role("main").get_by_role("link", name="web", exact=True).click()
    page.get_by_role("tab", name="Terminal").click()
    expect(rows).to_contain_text(f"42 {MARKUP}")
    page.locator(".vm-shell textarea").focus()
    page.keyboard.type("clear; echo st''ill here\n")
    expect(rows).to_contain_text("still here")
    button("End the shell").click()
    expect(page.get_by_text("The shell has ended.")).to_be_visible()
    button("Open a shell").click()
    expect(button("End the shell")).to_be_visible()
    page.keyboard.type("exit\n")
    expect(page.get_by_text("The shell has ended.")).to_be_visible()
    page.get_by_role("tab", name="Details").click()
    expect(page.get_by_text(f"GREETING={MARKUP}")).to_be_visible()
    expect(page.get_by_text(f"{user / 'projects'} → /data (read only)")).to_be_visible()
    shot("details")
    readable(page, screenshots, "details")
    button("Delete web").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(heading("No containers yet")).to_be_visible()

    # Volumes, networks and images.
    go("Volumes")
    button("Create a volume").click()
    dialog.get_by_label("Name").fill("cache")
    shot("create-volume")
    dialog.get_by_role("button", name="Create", exact=True).click()
    button("Delete cache").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    button("Delete data").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(page.get_by_text("No volumes yet")).to_be_visible()
    go("Networks")
    button("Create a network").click()
    dialog.get_by_label("Name").fill("private")
    dialog.get_by_label("Subnet (optional)").fill("10.77.0.0/24")
    shot("create-network")
    readable(page, screenshots, "create-network")
    dialog.get_by_role("button", name="Create", exact=True).click()
    expect(page.get_by_role("cell", name="10.77.0.0/24")).to_be_visible()
    button("Delete shop").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(button("Delete shop")).to_have_count(0)
    lines = [
        {"status": "Downloading", "id": "0123456789ab", "progressDetail": {}, "progress": "[=>  ] 1MB/2MB"},
        {"status": "Pull complete", "id": "0123456789ab", "progressDetail": {}},
        {"status": "Status: Downloaded newer image for nginx:alpine"},
    ]
    page.route("**/api/images/pull", lambda route: route.fulfill(body="".join(json.dumps(x) + "\n" for x in lines)))
    go("Images")
    button("Pull an image").click()
    dialog.get_by_label("Image").fill("nginx:alpine")
    dialog.get_by_role("button", name="Pull", exact=True).click()
    expect(dialog.get_by_label("Progress")).to_have_text(
        "0123456789ab: Pull complete Status: Downloaded newer image for nginx:alpine"
    )
    dialog.get_by_role("button", name="Close").click()
    button("Delete local/web:v1").click()
    dialog.get_by_role("button", name="Delete", exact=True).click()
    expect(heading("No images yet")).to_be_visible()

    # Explore finds an image, and its Pull opens this page's dialog.
    page.route("**/api/hub/**", lambda route: route.fulfill(status=502, json={"message": "Docker Hub is away"}))
    go("Explore")
    expect(page.get_by_text("Docker Hub is away")).to_be_visible()
    go("Engine")
    expect(page.get_by_text("directly on this computer")).to_be_visible()
    # This computer has no VM to open a shell in.
    expect(page.get_by_role("link", name="VM shell")).to_have_count(0)

    # The VM's screens, with stand-in answers.
    machine = {"state": "stopped", "cpus": 4, "memory": 4096, "disk": 64, "ports": ["127.0.0.1:8080"]}
    page.route("**/api/machine", lambda route: route.fulfill(json=machine))

    def switch(state):
        def answer(route):
            machine["state"] = state
            route.fulfill(json=machine)

        return answer

    page.route("**/api/machine/start", lambda route: route.fulfill(status=500, json={"message": "no space left"}))
    page.route("**/api/machine/stop", switch("stopped"))
    page.reload()
    # A section that needs the VM says why it is empty.
    expect(heading("The Bocker VM is stopped")).to_be_visible()
    go("Dashboard")
    expect(heading("The Bocker VM is stopped")).to_be_visible()
    button("Start the VM").click()
    expect(page.get_by_role("alert")).to_have_text("no space left")
    shot("stopped")
    readable(page, screenshots, "stopped")
    held = []
    page.route("**/api/machine/start", held.append)
    button("Start the VM").click()
    expect(heading("The Bocker VM is starting")).to_be_visible()
    expect(button("Starting…")).to_be_disabled()
    shot("starting")
    readable(page, screenshots, "starting")
    arrive(page, held, 1)
    switch("running")(held[0])
    expect(heading("The Bocker VM is running")).to_be_visible()
    expect(page.get_by_text("It keeps running, with your containers, when you close this page")).to_be_visible()
    shot("running")
    readable(page, screenshots, "running")
    button("Stop the VM").click()
    dialog.get_by_role("button", name="Cancel").click()
    expect(heading("The Bocker VM is running")).to_be_visible()
    go("Engine")
    expect(page.get_by_text("4096 MiB")).to_be_visible()
    shot("engine")
    go("Dashboard")
    button("Stop the VM").click()
    dialog.get_by_role("button", name="Stop the VM").click()
    expect(heading("The Bocker VM is stopped")).to_be_visible()

    # A phone's width, and a page without a key.
    page.unroute_all()
    page.set_viewport_size({"width": 390, "height": 844})
    page.reload()
    for name in ("Dashboard", "Containers", "Images", "Networks", "Engine"):
        go(name)
        expect(heading(name)).to_be_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), name
    page.evaluate("sessionStorage.clear()")
    # The address was used: its code gives no key again.
    page.goto(address)
    expect(heading("Open Bocker from your terminal")).to_be_visible()


# Screens that the walk above doesn't reach, with stand-in answers.
CONTAINER = {
    "Id": "a1" * 32,
    "Names": ["/shop-web-1"],
    "Image": "shop:v1",
    "State": "running",
    "Status": "Up 2 minutes",
    "Labels": {"com.docker.compose.project": "shop"},
    "Ports": [
        {"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"},
        {"IP": "::", "PrivatePort": 80, "PublicPort": 8080, "Type": "tcp"},
        {"IP": "192.168.1.5", "PrivatePort": 90, "PublicPort": 9000, "Type": "tcp"},
        {"IP": "0.0.0.0", "PrivatePort": 53, "PublicPort": 5353, "Type": "udp"},
        {"PrivatePort": 7, "Type": "tcp"},
    ],
}


def arrive(page, held, count):
    """Waits for the held requests: the page can show a state before its request gets here."""
    until(page, lambda: len(held) >= count)
    assert len(held) == count, len(held)


class Answers:
    """Answers the page's requests: JSON, text, (status, JSON), or a function of the route."""

    def __init__(self, page):
        self.page = page
        self.sent = []
        self.held = []
        self.answers = {
            "/api/session": lambda route: route.continue_(),
            "/api/machine": {"state": "none"},
            "/api/events": self.held.append,
            "/api/info": {"ServerVersion": "1", "NCPU": 2, "MemTotal": 2_000_000_000, "OperatingSystem": "Linux"},
            "/api/containers": [],
            "/api/usage": {},
            "/api/images": [],
            "/api/volumes": {"Volumes": []},
            "/api/networks": [],
        }
        page.route("**/api/**", self.answer)

    def __setitem__(self, path, answer):
        self.answers[path] = answer

    def answer(self, route):
        path = urlsplit(route.request.url).path
        if route.request.method == "POST":
            self.sent.append((path, route.request.post_data_json))
        answer = self.answers.get(path, (404, {"message": f"no stand-in for {path}"}))
        if callable(answer):
            answer(route)
        elif isinstance(answer, str):
            route.fulfill(body=answer)
        elif isinstance(answer, tuple):
            route.fulfill(status=answer[0], json=answer[1])
        else:
            route.fulfill(json=answer)

    def posted(self, path):
        return [body for sent, body in self.sent if sent == path]

    def refresh(self):
        """What the page does when the user comes back to its tab."""
        self.page.evaluate("document.dispatchEvent(new Event('visibilitychange'))")


def show(page, section):
    page.evaluate("location.hash = '#engine'")
    expect(page.get_by_role("heading", name="Engine", exact=True)).to_be_visible()
    page.evaluate(f"location.hash = '#{section}'")


def part_containers(page, api):
    api["/api/containers"] = [CONTAINER]
    show(page, "containers")
    table = page.get_by_role("table")
    expect(table.get_by_role("cell", name="shop", exact=True)).to_be_visible()

    # Published TCP ports open the container's own page, without a way back
    # into this one.
    expect(table.get_by_role("link", name="8080")).to_have_count(1)
    expect(table.get_by_role("link", name="9000")).to_have_attribute("href", "http://192.168.1.5:9000/")
    expect(table.get_by_text("5353/udp")).to_be_visible()
    expect(table.get_by_role("link", name="5353")).to_have_count(0)
    page.context.route("http://127.0.0.1:8080/", lambda route: route.fulfill(body="the shop"))
    with page.expect_popup() as popup:
        table.get_by_role("link", name="8080").click()
    expect(popup.value.get_by_text("the shop")).to_be_visible()
    assert len(page.context.pages) == 2, "the link opened twice"
    assert popup.value.evaluate("opener") is None
    popup.value.close()

    # A refused action says why, and the row stays usable.
    api["/api/containers/stop"] = (500, {"message": "it doesn't end"})
    page.get_by_role("button", name="Stop shop-web-1").click()
    expect(page.get_by_role("alert")).to_have_text("it doesn't end")
    assert api.posted("/api/containers/stop") == [{"id": CONTAINER["Id"]}]

    # A refresh leaves the keyboard where it was.
    remove = page.get_by_role("button", name="Delete shop-web-1")
    expect(page.get_by_role("button", name="Stop shop-web-1")).to_be_enabled()
    remove.focus()
    api["/api/containers"] = [{**CONTAINER, "Status": "Up 3 minutes"}]
    api.refresh()
    expect(table.get_by_text("Up 3 minutes")).to_be_visible()
    expect(remove).to_be_focused()
    remove.click()
    expect(page.get_by_role("dialog").get_by_text("It is running, and will be stopped first.")).to_be_visible()
    page.get_by_role("button", name="Cancel").click()
    assert not api.posted("/api/containers/remove")


def part_log(page, api):
    state = {"Status": "exited", "ExitCode": 3, "StartedAt": "1"}
    api["/api/container"] = {"Id": CONTAINER["Id"], "Name": "/shop-web-1", "State": state}
    api["/api/logs"] = "\x1b[1;31mred\x1b[0m\r\n10%\r100%\n\x1b]0;title\x07end\n"
    show(page, "containers/shop-web-1")
    log = page.get_by_role("log")
    expect(log).to_contain_text("end")
    text = log.evaluate("item => item.textContent")
    assert text == "red\n100%\nend\n", repr(text)
    check_console(page, ".logs")
    expect(page.get_by_text("This is the end of its log.")).to_be_visible()
    expect(page.get_by_text("Stopped (exit code 3)")).to_be_visible()
    # A container that started again has a new log.
    api["/api/logs"] = "second run\n"
    state |= {"Status": "running", "StartedAt": "2"}
    api.refresh()
    expect(log).to_have_text("second run")
    api["/api/container"] = (404, {"message": "No such container: shop-web-1"})
    api.refresh()
    expect(page.get_by_text("No such container")).to_be_visible()


def part_run(page, api):
    api["/api/image"] = {"Config": {"ExposedPorts": {"53/udp": {}}}}
    replies = []

    def reply(route):
        status, body = replies.pop(0)
        route.fulfill(status=status, json=body)

    api["/api/containers/run"] = reply
    show(page, "containers")
    page.get_by_role("button", name="Run a container").click()
    dialog = page.get_by_role("dialog", name="Run a container")
    run = dialog.get_by_role("button", name="Run", exact=True)
    with page.expect_response("**/api/image?*"):
        dialog.get_by_label("Image").fill("shop:v2")
        dialog.get_by_label("Name (optional)").fill("shop")
    # Only a TCP port is a suggestion.
    expect(dialog.get_by_label("Port in the container")).to_have_value("")
    dialog.get_by_label("Port on this computer").fill("8080")
    dialog.get_by_label("Port in the container").fill("80")
    dialog.get_by_label("Variables").fill("A=1\n\nB=two words\n")
    dialog.get_by_role("button", name="Add a folder").click()
    dialog.get_by_role("button", name="Remove folder 1").click()
    dialog.get_by_label("Command").fill("echo 'oops")
    run.click()
    expect(dialog.get_by_role("alert")).to_contain_text("without its pair")
    assert not api.posted("/api/containers/run")

    # An image that isn't here is pulled first, and the home folder needs a yes.
    dialog.get_by_label("Command").fill("""sh -c "echo 'a b'  c" x\\ y ''""")
    api["/api/images/pull"] = json.dumps({"status": "Pulling"}) + "\n"
    replies += [
        (404, {"message": "no such image"}),
        (409, {"message": "It holds your whole home folder.", "confirm": "home"}),
        (500, {"message": "port is taken"}),
    ]
    run.click()
    question = page.get_by_role("dialog", name="Share your whole home folder?")
    expect(question.get_by_text("It holds your whole home folder.")).to_be_visible()
    assert api.posted("/api/images/pull") == [{"image": "shop:v2"}]
    question.get_by_role("button", name="Share it").click()
    expect(dialog.get_by_role("alert")).to_have_text("port is taken")
    sent = api.posted("/api/containers/run")
    assert [body.get("shareHome", False) for body in sent] == [False, False, True], sent
    assert sent[0] == {
        "image": "shop:v2",
        "name": "shop",
        "hostPort": 8080,
        "containerPort": 80,
        "env": ["A=1", "B=two words"],
        "command": ["sh", "-c", "echo 'a b'  c", "x y", ""],
        "folders": [],
    }, sent[0]
    replies.append((200, {"Id": "b2"}))
    run.click()
    expect(dialog).to_have_count(0)


def part_folders(page, api):
    folders = {
        "": {"path": "/home/u", "parent": "/home", "folders": ["work"]},
        "/home": {"path": "/home", "parent": "/", "folders": ["u"]},
        "/home/u": {"path": "/home/u", "parent": "/home", "folders": ["work"]},
        r"C:\Users": {"path": r"C:\Users", "parent": "C:\\", "folders": ["me"]},
        r"C:\Users\me": {"path": r"C:\Users\me", "parent": r"C:\Users", "folders": []},
    }

    def answer(route):
        [path] = parse_qs(urlsplit(route.request.url).query, keep_blank_values=True)["path"]
        found = folders.get(path)
        route.fulfill(status=200 if found else 404, json=found or {"message": f"Can't open {path}"})

    api["/api/folders"] = answer
    show(page, "containers")
    page.get_by_role("button", name="Run a container").click()
    dialog = page.get_by_role("dialog", name="Run a container")
    dialog.get_by_role("button", name="Add a folder").click()
    folder = dialog.get_by_label("Folder 1 on this computer")
    picker = page.get_by_role("dialog", name="Choose a folder")
    pick = lambda name: picker.get_by_role("button", name=name, exact=True)
    # A path that isn't there starts from the home folder.
    folder.fill("/nowhere")
    dialog.get_by_role("button", name="Choose…").click()
    expect(picker.get_by_text("/home/u", exact=True)).to_be_visible()
    pick("↑ Up one folder").click()
    pick("u").click()
    # One that can't be opened keeps the last one.
    pick("work").click()
    expect(picker.get_by_role("alert")).to_have_text("Can't open /home/u/work")
    pick("Choose this folder").click()
    expect(folder).to_have_value("/home/u")
    # Windows separates folders in its own way.
    folder.fill(r"C:\Users")
    dialog.get_by_role("button", name="Choose…").click()
    pick("me").click()
    expect(picker.get_by_text(r"C:\Users\me", exact=True)).to_be_visible()
    pick("Cancel").click()
    expect(folder).to_have_value(r"C:\Users")
    dialog.get_by_role("button", name="Cancel").click()


def part_images(page, api):
    created = time.time() - 2 * 86400
    image = {"Id": f"sha256:{'c3' * 32}", "Size": 1_500_000, "Created": created}
    untagged = {"Id": f"sha256:{'d4' * 32}", "Size": 0, "Created": created, "RepoTags": ["<none>:<none>"]}
    api["/api/images"] = [{**image, "RepoTags": ["shop:v1", "shop:latest"]}, untagged]
    show(page, "images")
    row = lambda name: page.get_by_role("row").filter(has_text=name)
    expect(row("shop:v1")).to_contain_text("1.5 MB")
    expect(row("shop:v1")).to_contain_text("2 days ago")
    expect(row("shop:latest")).to_be_visible()
    expect(row("Untagged")).to_contain_text("d4d4d4d4d4d4")

    # An untagged image goes by its ID, and a refusal stays in the dialog.
    api["/api/images/remove"] = (409, {"message": "a container uses it"})
    page.get_by_role("button", name="Delete d4d4d4d4d4d4").click()
    dialog = page.get_by_role("dialog")
    dialog.get_by_role("button", name="Delete").click()
    expect(dialog.get_by_role("alert")).to_have_text("a container uses it")
    assert api.posted("/api/images/remove") == [{"id": untagged["Id"]}]
    dialog.get_by_role("button", name="Cancel").click()

    # A pull that fails says why, and can be tried again.
    api["/api/images/pull"] = '{"status":"Pulling"}\n{"error":"manifest unknown"}\n'
    page.get_by_role("button", name="Pull an image").click()
    dialog.get_by_label("Image").fill(" shop:v9 ")
    pull = dialog.get_by_role("button", name="Pull", exact=True)
    pull.click()
    expect(dialog.get_by_role("alert")).to_have_text("manifest unknown")
    expect(pull).to_be_enabled()
    assert api.posted("/api/images/pull") == [{"image": "shop:v9"}]
    dialog.get_by_role("button", name="Cancel").click()


def part_networks(page, api):
    subnet = {"Config": [{"Subnet": "10.89.0.0/24"}]}
    api["/api/networks"] = [
        {"Name": "bridge", "Driver": "bridge", "IPAM": subnet},
        {"Name": "shop", "Driver": "bridge"},
    ]
    show(page, "networks")
    expect(page.get_by_role("cell", name="10.89.0.0/24")).to_be_visible()
    expect(page.get_by_role("button", name="Delete shop")).to_be_visible()
    # Bocker makes this one itself.
    expect(page.get_by_role("button", name="Delete bridge")).to_have_count(0)


def part_create(page, api):
    """Volumes and networks come from forms, and a refusal stays in the form."""
    dialog = page.get_by_role("dialog")
    create = dialog.get_by_role("button", name="Create", exact=True)
    show(page, "volumes")
    page.get_by_role("button", name="Create a volume").click()
    create.click()
    assert not api.posted("/api/volumes/create"), "a volume needs a name"
    dialog.get_by_label("Name").fill(" data ")
    api["/api/volumes/create"] = (409, {"message": "There is already a volume with the name data"})
    create.click()
    expect(dialog.get_by_role("alert")).to_have_text("There is already a volume with the name data")
    expect(create).to_be_enabled()
    api["/api/volumes/create"] = {"Name": "data"}
    api["/api/volumes"] = {"Volumes": [{"Name": "data", "Driver": "local"}]}
    create.click()
    expect(dialog).to_have_count(0)
    expect(page.get_by_role("cell", name="local")).to_be_visible()
    assert api.posted("/api/volumes/create") == [{"name": "data"}] * 2

    show(page, "networks")
    page.get_by_role("button", name="Create a network").click()
    dialog.get_by_label("Name").fill("shop")
    dialog.get_by_label("Subnet (optional)").fill("10.77.0.0/24")
    dialog.get_by_label("Gateway (optional)").fill("10.77.0.9")
    dialog.get_by_label("No access to the internet").check()
    api["/api/networks/create"] = {"Id": "1"}
    api["/api/networks"] = [{"Name": "shop", "Driver": "bridge"}]
    create.click()
    expect(dialog).to_have_count(0)
    expect(page.get_by_role("button", name="Delete shop")).to_be_visible()
    form = {"name": "shop", "subnet": "10.77.0.0/24", "gateway": "10.77.0.9", "internal": True}
    assert api.posted("/api/networks/create") == [form]


def part_usage(page, api):
    """The CPU and memory of running containers, from two samples and then again and again."""
    web = CONTAINER["Id"]
    sample = {"cpu": 0, "system": 0, "cpus": 4, "memory": 12_000_000, "limit": 2_000_000_000}

    def usage(route):
        sample["cpu"] += 5
        sample["system"] += 100
        route.fulfill(json={web: sample})

    api["/api/usage"] = usage
    stopped = {**CONTAINER, "Id": "b" * 64, "Names": ["/old"], "State": "exited", "Status": "Exited", "Ports": []}
    api["/api/containers"] = [CONTAINER, stopped]
    show(page, "containers")
    row = page.get_by_role("row", name="shop-web-1")
    expect(row.locator(".usage")).to_have_text("20.0%12 MB")
    expect(page.get_by_role("row", name="old").locator(".usage")).to_have_text("")
    # It follows without a new table, so the keyboard stays where it is.
    page.evaluate("document.querySelector('.usage').closest('table').mark = true")
    sample["memory"] = 340_000_000
    expect(row.locator(".usage")).to_have_text("20.0%340 MB")
    assert page.evaluate("document.querySelector('.usage').closest('table').mark")
    # A new table has the last numbers at once.
    api["/api/usage"] = (500, {"message": "no"})
    api["/api/containers"] = [{**CONTAINER, "Status": "Up 3 minutes"}]
    api.refresh()
    expect(page.get_by_text("Up 3 minutes")).to_be_visible()
    expect(row.locator(".usage")).to_have_text("20.0%340 MB")

    # One container has them beside its state, with its own limit.
    details = {
        "Id": web,
        "Name": "/shop-web-1",
        "State": {"Status": "running", "StartedAt": "1"},
        "HostConfig": {"Memory": 512_000_000},
    }
    api["/api/container"] = details
    api["/api/logs"] = ""
    api["/api/usage"] = usage
    page.evaluate("location.hash = '#containers/shop-web-1'")
    expect(page.locator(".head .usage")).to_have_text("20.0% CPU, 340 MB of 512 MB memory")
    # Nobody asks for them in another section.
    show(page, "images")
    expect(page.get_by_role("heading", name="Images", exact=True)).to_be_visible()
    before = sample["cpu"]
    page.wait_for_timeout(3500)
    assert sample["cpu"] <= before + 5, "it still asks"


def part_events(page, api):
    # A hidden page holds no connection, and follows again when it shows.
    expect(page.locator("#engine")).to_contain_text("running")
    arrive(page, api.held, 1)
    hide = "Object.defineProperty(document, 'hidden', {value: %s, configurable: true})"
    page.evaluate(hide % "true")
    with page.expect_event("requestfailed", lambda request: request.url.endswith("/api/events")):
        api.refresh()
    page.evaluate(hide % "false")
    api.refresh()
    arrive(page, api.held, 2)
    # When the stream ends, as with the engine, the page looks again.
    api["/api/containers"] = [CONTAINER]
    show(page, "containers")
    expect(page.get_by_text("Up 2 minutes")).to_be_visible()
    api["/api/containers"] = []
    api.held.pop().fulfill(body='{"Type":"container"}\n')
    expect(page.get_by_text("No containers yet")).to_be_visible(timeout=3000)


def part_session(page, api, again):
    api["/api/machine"] = lambda route: route.abort()
    api.refresh()
    expect(page.locator("#engine")).to_contain_text("interface has stopped")
    # Another `bocker ui` has another key.
    api["/api/machine"] = (401, {"message": "This page's key is old."})
    api.refresh()
    expect(page.get_by_role("heading", name="Open Bocker from your terminal")).to_be_visible()
    expect(page.get_by_text("This page's key is old.")).to_be_visible()
    expect(page.get_by_role("navigation")).to_have_count(0)
    # The theme needs no key, and the terminal's look does.
    page.get_by_role("button", name="Settings").click()
    settings = page.get_by_role("dialog", name="Settings")
    settings.get_by_role("radio", name="Dark").check()
    expect(page.locator("html")).to_have_attribute("data-theme", "dark")
    expect(settings.get_by_role("group", name="Terminal theme")).to_have_count(0)
    settings.get_by_role("button", name="Done").click()
    # Its address works in this same tab.
    api["/api/machine"] = {"state": "none"}
    page.goto(again())
    expect(page.locator("#engine")).to_contain_text("running")
    expect(page.get_by_role("navigation")).to_be_visible()


def part_dashboard(page, api):
    machine = {"state": "not created"}
    api["/api/machine"] = machine
    page.reload()
    heading = lambda name: page.get_by_role("heading", name=name, exact=True)
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    alert = page.get_by_role("main").get_by_role("alert")
    # The first start is a download, so the page says so and asks for nothing
    # that needs the VM.
    expect(page.get_by_text("The first start downloads it")).to_be_visible()
    expect(page.locator(".tile")).to_have_count(0)
    api["/api/machine/start"] = (500, {"message": "no space left"})
    button("Start the VM").click()
    expect(alert).to_have_text("no space left")

    # The next try takes the message away, and shows what the VM holds.
    held = []
    api["/api/machine/start"] = held.append
    button("Start the VM").click()
    expect(button("Starting…")).to_be_disabled()
    expect(alert).to_have_count(0)
    # A refresh in the meantime doesn't bring the button back.
    api.refresh()
    expect(button("Starting…")).to_be_disabled()
    stopped = {**CONTAINER, "Id": "b2" * 32, "Names": ["/old"], "State": "exited"}
    api["/api/containers"] = [CONTAINER, stopped]
    api["/api/images"] = [{"Id": "c3"}]
    api["/api/volumes"] = {"Volumes": None}
    machine["state"] = "running"
    arrive(page, held, 1)
    held[0].fulfill(json=machine)
    for text in ("1 of 2 containers running", "1 image", "0 volumes", "0 networks"):
        expect(page.get_by_role("link", name=text, exact=True)).to_be_visible()
    running = page.locator(".running")
    expect(running.get_by_role("link")).to_have_text(["shop-web-1"])
    expect(running).to_contain_text("Up 2 minutes")

    # A stop that fails leaves the VM as it is.
    api["/api/machine/stop"] = held.append
    button("Stop the VM").click()
    page.get_by_role("dialog").get_by_role("button", name="Stop the VM").click()
    expect(heading("The Bocker VM is stopping")).to_be_visible()
    expect(button("Stopping…")).to_be_disabled()
    arrive(page, held, 2)
    held[1].fulfill(status=500, json={"message": "it doesn't answer"})
    expect(heading("The Bocker VM is running")).to_be_visible()
    expect(alert).to_have_text("it doesn't answer")
    # The page follows a stop from the terminal.
    machine["state"] = "stopped"
    api.refresh()
    expect(heading("The Bocker VM is stopped")).to_be_visible()
    expect(page.locator("#engine")).to_have_text("The Bocker VM is stopped")


INFO = """Client: Bocker 9.8.7
 Version:    9.8.7
 Debug Mode: false

Server:
 Containers: 1
 Runtimes: youki
 Name: sams-laptop
 ID: 0123456789abcdef
 Docker Root Dir: /home/sam/.local/share/bocker
 Debug Mode: false
"""


def part_diagnostics(page, api):
    """The version beside the name, and a report to copy when something doesn't work."""
    machine = {"state": "running", "version": "9.8.7"}
    report = {
        "facts": [["Bocker", "9.8.7 (darwin/arm64)"], ["Engine", "Bocker VM (vfkit), running"]],
        "info": INFO,
        "problem": None,
        "outdated": None,
        "homes": ["/home/sam", "/mnt/people/sam"],
    }
    api["/api/machine"] = machine
    api["/api/diagnostics"] = report
    page.reload()
    main = page.get_by_role("main")
    button = lambda name: page.get_by_role("button", name=name, exact=True)
    shown = page.get_by_role("region", name="Report")
    copied = lambda: page.evaluate("window.copied")
    page.evaluate("Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: async (text) => { window.copied = text; } } })")

    # The version is beside the name in every theme, and opens the report.
    version = page.get_by_role("banner").get_by_role("link", name="v9.8.7")
    places = set()
    for look in LOOKS:
        page.evaluate(SHOW_LOOK, look)
        name, label = page.locator(".brand-name").bounding_box(), version.bounding_box()
        assert 0 < label["x"] - name["x"] - name["width"] < 20, (look, name, label)
        assert name["y"] < label["y"] + label["height"] / 2 < name["y"] + name["height"], (look, name, label)
        assert label["height"] >= 24, (look, label)
        places.add(str(label))
    assert len(places) == 1, places
    page.evaluate(SHOW_LOOK, LOOKS[0])
    version.click()
    expect(page.get_by_role("heading", name="Diagnostics", exact=True)).to_be_visible()
    expect(page.get_by_role("navigation").get_by_role("link", name="Diagnostics")).to_have_attribute("aria-current", "page")

    # It has the facts of this computer and of the browser, then what `bocker info` says.
    expect(shown).to_contain_text("Containers: 1")
    for text in ("9.8.7 (darwin/arm64)", "Bocker VM (vfkit), running", page.evaluate("navigator.userAgent"), "lightsout"):
        expect(shown).to_contain_text(text)
    # Personal details are hidden first. What the page shows is what it copies.
    for text in ("sams-laptop", "0123456789abcdef", "/home/sam"):
        expect(shown).not_to_contain_text(text)
    expect(shown).to_contain_text("Docker Root Dir: ~/.local/share/bocker")
    expect(shown).to_contain_text("Containers: 1")
    button("Copy report").click()
    expect(page.get_by_role("status").filter(has_text="Copied")).to_be_visible()
    assert copied() == f"```text\n{shown.inner_text().strip()}\n```\n", copied()
    expect(button("Copy report")).to_be_visible(timeout=4000)
    hide = page.get_by_role("checkbox", name="Hide personal details")
    hide.uncheck()
    for text in ("Name: sams-laptop", "ID: 0123456789abcdef", "/home/sam/.local"):
        expect(shown).to_contain_text(text)
    button("Copy report").click()
    assert until(page, lambda: "sams-laptop" in copied())
    hide.check()
    expect(shown).not_to_contain_text("sams-laptop")

    # It follows what changes, but leaves a text that the user selects alone.
    report["info"] = INFO.replace("Containers: 1", "Containers: 2")
    api.refresh()
    expect(shown).to_contain_text("Containers: 2")
    shown.select_text()
    report["info"] = INFO.replace("Containers: 1", "Containers: 3")
    with page.expect_response("**/api/diagnostics"):
        api.refresh()
    page.wait_for_timeout(100)
    expect(shown).to_contain_text("Containers: 2")
    page.evaluate("getSelection().removeAllRanges()")
    api.refresh()
    expect(shown).to_contain_text("Containers: 3")

    # A browser that refuses to copy leaves the text selected.
    page.evaluate("() => { navigator.clipboard.writeText = () => Promise.reject(new Error('no')); }")
    button("Copy report").click()
    expect(page.get_by_role("status").filter(has_text="selected")).to_be_visible()
    assert "Containers: 3" in page.evaluate("getSelection().toString()")

    # A VM that an update left behind is a usual reason for trouble, so the page says it.
    report["outdated"] = "The Bocker VM still runs an older Bocker."
    page.reload()
    expect(main.get_by_text("still runs an older Bocker")).to_be_visible()
    report["outdated"] = None

    # A stopped VM: the report has what this computer knows, and why the VM didn't start.
    machine["state"] = "stopped"
    report |= {"info": None, "problem": "The Bocker VM is stopped", "facts": [["Engine", "Bocker VM (vfkit), stopped"]]}
    api.refresh()
    expect(shown).to_contain_text("The Bocker VM is stopped")
    expect(shown).not_to_contain_text("Client:")
    expect(button("Copy report")).to_be_visible()
    api["/api/machine/start"] = (500, {"message": "can't read /home/sam/vm/disk, or /data/sam/disk"})
    button("Start the VM").click()
    expect(shown).to_contain_text("can't read ~/vm/disk, or /data/<user>/disk")
    machine["state"] = "running"
    report |= {"info": INFO, "problem": None}
    api["/api/machine/start"] = machine
    button("Start the VM").click()
    expect(shown).to_contain_text("Containers: 1")
    expect(button("Start the VM")).to_have_count(0)

    # An error of the page itself still leaves something to copy.
    api["/api/diagnostics"] = (500, {"message": "it broke"})
    page.reload()
    expect(shown).to_contain_text("it broke")
    expect(shown).to_contain_text("Mozilla")
    api["/api/diagnostics"] = report

    # Panes has a key for it, and keys for the sections after the ninth.
    page.evaluate("localStorage.setItem('bocker-look', 'panes')")
    page.reload()
    expect(page.locator("#command")).to_contain_text("bocker info")
    expect(page.locator("#keys")).to_contain_text("c copy report")
    page.keyboard.press("8")
    expect(page.get_by_role("heading", name="Engine", exact=True)).to_be_visible()
    expect(page.locator("#keys")).to_contain_text("1-9 0 sections")
    page.keyboard.press("0")
    expect(shown).to_contain_text("Containers: 1")
    page.evaluate("Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text) => { window.copied = text; } } })")
    page.keyboard.press("c")
    assert until(page, lambda: copied() and "Containers: 1" in copied())

    # Without a report yet, there is nothing to copy.
    waiting = []
    api["/api/diagnostics"] = waiting.append
    page.reload()
    page.evaluate("Object.defineProperty(navigator, 'clipboard', { value: { writeText: async (text) => { window.copied = text; } } })")
    expect(page.get_by_role("heading", name="Diagnostics", exact=True)).to_be_visible()
    page.keyboard.press("c")
    expect(button("Copy report")).to_be_disabled()
    expect(page.locator("#keys")).not_to_contain_text("c copy report")
    assert copied() is None, copied()
    assert until(page, lambda: waiting)
    api["/api/diagnostics"] = report
    for route in waiting:
        route.fulfill(json=report)
    expect(shown).to_contain_text("Containers: 1")
    expect(page.locator("#keys")).to_contain_text("c copy report")
    page.keyboard.press("c")
    assert until(page, lambda: copied() and "Containers: 1" in copied())
    page.evaluate("localStorage.setItem('bocker-look', 'lightsout')")
    page.set_viewport_size({"width": 390, "height": 844})
    page.reload()
    expect(version).to_be_visible()
    expect(shown).to_be_visible()
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    # Without a key for the page, there is no version and no way to the report.
    page.evaluate("sessionStorage.clear()")
    page.reload()
    expect(page.get_by_role("heading", name="Open Bocker from your terminal")).to_be_visible()
    expect(version).to_have_count(0)


def part_shell(page, api):
    api["/api/machine"] = {"state": "running"}
    api["/api/terminal"] = (500, {"message": "no themes"})
    page.reload()
    page.get_by_role("navigation").get_by_role("link", name="VM shell").click()
    expect(page.get_by_text("no themes")).to_be_visible()
    themes = [{"name": "Match the app", "builtIn": True, "match": "app"}]
    api["/api/terminal"] = {"theme": "Match the app", "themes": themes, "path": "/t.json", "error": None}

    # A refusal says why, and the user can try again.
    api["/api/shell"] = (429, {"message": "3 shells are open already."})
    start = page.get_by_role("button", name="Open a shell")
    start.click()
    expect(page.get_by_text("3 shells are open already.")).to_be_visible()
    expect(start).to_be_enabled()
    # The first yes lasts until the page closes.
    api["/api/shell"] = (409, {"message": "It reaches your files.", "confirm": "home"})
    start.click()
    expect(page.get_by_role("dialog").get_by_text("It reaches your files.")).to_be_visible()
    api["/api/shell"] = lambda route: route.fulfill(body="hello\n", headers={"X-Bocker-Shell": "s1"})
    page.get_by_role("dialog").get_by_role("button", name="Open the shell").click()
    expect(page.get_by_text("The shell has ended.")).to_be_visible()
    expect(page.locator(".xterm-rows")).to_contain_text("hello")
    with page.expect_response("**/api/shell"):
        start.click()
    expect(start).to_be_enabled()
    asked = [body["shareHome"] for body in api.posted("/api/shell")]
    assert asked == [False, False, True, True], asked
    # A server that still says no isn't asked for ever.
    api["/api/shell"] = (409, {"message": "It reaches your files.", "confirm": "home"})
    start.click()
    expect(page.get_by_role("alert").get_by_text("It reaches your files.")).to_be_visible()
    expect(page.get_by_role("dialog")).to_have_count(0)
    # Nothing is typed into a shell that has ended.
    page.locator(".vm-shell textarea").focus()
    page.keyboard.type("x")
    assert not api.posted("/api/shell/input")


def part_terminal(page, api):
    """Each container has a shell of its own, which goes to the Engine API with its ID."""
    themes = [{"name": "Match the app", "builtIn": True, "match": "app"}]
    api["/api/terminal"] = {"theme": "Match the app", "themes": themes, "path": "/t.json", "error": None}
    api["/api/logs"] = "a line\n"
    state = {"Status": "running", "ExitCode": 0, "StartedAt": "1"}
    api["/api/container"] = {"Id": "one", "Name": "/first", "State": state}
    api["/api/shell/container"] = (409, {"message": "The container has no shell."})
    show(page, "containers/first")
    page.get_by_role("tab", name="Terminal").click()
    expect(page.get_by_role("tabpanel", name="Terminal")).to_be_visible()
    start = page.get_by_role("button", name="Open a shell")
    start.click()
    expect(page.get_by_role("alert").get_by_text("The container has no shell.")).to_be_visible()
    expect(start).to_be_enabled()
    api["/api/shell/container"] = lambda route: route.fulfill(body="hello from one\n", headers={"X-Bocker-Shell": "s1"})
    start.click()
    rows = page.locator(".xterm-rows")
    expect(rows).to_contain_text("hello from one")
    expect(page.locator(".shell-bar .who")).to_have_text("first")
    # No question here: this shell reaches only what the container does.
    expect(page.get_by_role("dialog")).to_have_count(0)
    sent = api.posted("/api/shell/container")
    assert [body["container"] for body in sent] == ["one", "one"] and sent[0]["rows"] > 1, sent
    # The output stays when the container starts again, but another container doesn't get it.
    state |= {"StartedAt": "2"}
    api.refresh()
    expect(rows).to_contain_text("hello from one")
    api["/api/container"] = {"Id": "two", "Name": "/second", "State": state}
    show(page, "containers/second")
    page.get_by_role("tab", name="Terminal").click()
    expect(start).to_be_visible()
    expect(rows).to_have_count(0)


def part_menu(page, api):
    """The list of sections folds to a strip of icons, in every theme, and stays that way."""
    api["/api/containers"] = [CONTAINER]
    show(page, "containers")
    nav = page.get_by_role("navigation")
    fold = nav.get_by_role("button", name="Fold the menu")
    unfold = nav.get_by_role("button", name="Unfold the menu")
    images = nav.get_by_role("link", name="Images")
    width = lambda item: round(item.bounding_box()["width"])
    title = lambda: images.evaluate("item => getComputedStyle(item, '::after').opacity")
    for look in LOOKS:
        page.evaluate("look => localStorage.setItem('bocker-look', look)", look)
        page.reload()
        expect(fold).to_have_attribute("aria-expanded", "true")
        label = images.get_by_text("Images")
        before, room = width(nav), width(page.get_by_role("main"))
        assert width(label) > 30 and images.locator("svg").is_hidden(), look
        fold.click()
        expect(unfold).to_have_attribute("aria-expanded", "false")
        expect(unfold).to_be_focused()
        still(page)  # It slides.
        assert width(nav) < 110 and width(page.get_by_role("main")) >= room + before - 110, (look, width(nav))
        # Each section keeps its name, which shows beside the icon or the number.
        assert width(label) <= 1 and nav.get_by_role("link").count() >= 8, look
        assert images.locator("svg").is_visible() == (look != "panes"), look
        marks = nav.locator(".nav-section:not(.nav-outside)").evaluate_all("items => items.map((item) => getComputedStyle(item, '::before').content)")
        assert look != "panes" or all("counter" in mark for mark in marks), marks
        page.mouse.move(600, 5)
        assert until(page, lambda: title() == "0"), look
        images.hover()
        assert until(page, lambda: title() == "1"), look
        readable(page, None, "folded menu")
        # It stays folded, also in another section.
        page.reload()
        expect(unfold).to_be_visible()
        images.click()
        expect(page.get_by_role("heading", name="Images", exact=True)).to_be_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), look
        unfold.click()
        still(page)
        assert width(nav) == before, look
    # In Panes it has a key.
    page.locator("body").press("m")
    expect(unfold).to_be_visible()
    # The bar with the keys stays on top of the menu.
    page.set_viewport_size({"width": 1000, "height": 420})
    for button in (unfold, fold):
        on_top = page.evaluate("() => { const box = document.querySelector('#keys').getBoundingClientRect(); return Boolean(document.elementFromPoint(50, box.y + box.height / 2)?.closest('#keys')); }")
        assert on_top
        button.click()
    page.evaluate("localStorage.setItem('bocker-look', 'lightsout')")
    # A narrow page has the sections in a row, with their names.
    page.set_viewport_size({"width": 390, "height": 844})
    page.reload()
    expect(images).to_be_visible()
    expect(unfold).to_be_hidden()
    assert width(images.get_by_text("Images")) > 30


def part_panes(page, api):
    """Panes: the containers beside every section, the command, and the keyboard shortcuts."""
    stopped = {**CONTAINER, "Id": "b2" * 32, "Names": ["/old"], "State": "exited", "Status": "Exited (0)"}
    api["/api/containers"] = [CONTAINER, stopped]
    api["/api/container"] = {"Id": CONTAINER["Id"], "Name": "/shop-web-1", "State": {"Status": "running"}}
    api["/api/logs"] = "hello\n"
    api["/api/containers/start"] = {}
    api["/api/images"] = [{"Id": f"sha256:{'c3' * 32}", "Size": 1, "Created": 1, "RepoTags": ["shop:v1"]}]
    api["/api/image"] = {"Config": {}}
    show(page, "containers")
    api.refresh()
    nav = page.get_by_role("navigation")
    keys = page.locator("#keys")
    command = page.locator("#command")
    dialog = page.get_by_role("dialog")
    row = lambda name: page.get_by_role("row").filter(has_text=name)
    press = page.keyboard.press
    expect(nav.get_by_role("link", name="Containers")).to_have_text("Containers2")

    # The other themes have no shortcuts.
    expect(row("shop-web-1")).to_be_visible()
    press("n")
    press("4")
    expect(dialog).to_have_count(0)
    expect(keys).to_be_hidden()
    expect(command).to_be_hidden()
    expect(nav.get_by_role("link", name="shop-web-1")).to_have_count(0)
    page.evaluate("localStorage.setItem('bocker-look', 'panes')")
    page.reload()

    # A key acts on the row that has the focus, and only then.
    expect(row("shop-web-1")).to_be_visible()
    expect(command).to_contain_text("bocker ps --all")
    expect(keys).to_contain_text("run a container")
    expect(keys).not_to_contain_text("delete")
    press("d")
    expect(dialog).to_have_count(0)
    press("j")
    expect(keys).to_contain_text("s stop")
    press("ArrowDown")
    expect(row("old").get_by_role("link", name="old")).to_be_focused()
    expect(keys).to_contain_text("s start")
    press("s")
    expect(row("old").get_by_role("button", name="Start old")).to_be_enabled()
    assert api.posted("/api/containers/start") == [{"id": stopped["Id"]}]
    press("k")
    press("d")
    expect(dialog).to_contain_text("Delete shop-web-1?")
    # A dialog takes no shortcuts, and neither does typing.
    press("4")
    expect(dialog).to_have_count(1)
    press("Escape")
    press("/")
    page.keyboard.type("old4")
    expect(page.get_by_label("Filter containers")).to_have_value("old4")
    page.get_by_label("Filter containers").fill("")
    page.get_by_label("Filter containers").blur()

    # A container's log, and the way to it from the list of sections.
    press("j")
    press("l")
    expect(page.get_by_role("log")).to_contain_text("hello")
    expect(command).to_contain_text("bocker logs --follow shop-web-1")
    expect(nav.get_by_role("link", name="shop-web-1")).to_have_attribute("aria-current", "page")
    press("3")
    expect(page.get_by_role("heading", name="Images", exact=True)).to_be_visible()
    expect(row("shop:v1")).to_be_visible()
    press("j")
    press("r")
    expect(dialog.get_by_label("Image")).to_have_value("shop:v1")
    dialog.get_by_role("button", name="Cancel").click()
    press("Control+p")
    expect(dialog).to_have_count(0)
    theme = page.locator("html").get_attribute("data-theme")
    press("t")
    expect(page.locator("html")).not_to_have_attribute("data-theme", theme)
    press("?")
    expect(dialog).to_contain_text("open a container's log")
    dialog.get_by_role("button", name="Done").click()

    # A name that a shell would read as more than a name gets no command of its own.
    page.evaluate("location.hash = '#containers/a%3Bb'")
    expect(command).to_contain_text("bocker ps --all")
    page.set_viewport_size({"width": 390, "height": 844})
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    expect(keys).to_be_hidden()


def part_reference(page, api):
    """The CLI reference opens in a tab of its own, and works under its own security policy."""
    nav = page.get_by_role("navigation")
    link = nav.get_by_role("link", name="CLI reference")
    keys = page.locator("#keys")
    for look in LOOKS:
        page.evaluate("look => localStorage.setItem('bocker-look', look)", look)
        # An address without a section is no reason to mark the link as the open one.
        page.goto(page.url.split("#")[0])
        page.reload()
        expect(link).to_be_visible()
        expect(page.get_by_role("heading", name="Dashboard")).to_be_attached()
        expect(link).not_to_have_attribute("aria-current", "page")
        # It is no section: Panes gives it no number and no key.
        mark = link.evaluate("item => getComputedStyle(item, '::before').content")
        assert mark in ("none", "normal"), (look, mark)
        if look == "panes":
            expect(keys).to_contain_text("1-9 sections")
            # Its name lines up with the names of the sections, which have a number before them.
            left = lambda name: nav.get_by_role("link", name=name).locator("span").first.bounding_box()["x"]
            assert abs(left("CLI reference") - left("Engine")) < 2, (left("CLI reference"), left("Engine"))
        readable(page, None, "CLI reference link")
        nav.get_by_role("button", name="Fold the menu").click()
        still(page)
        assert link.locator("svg").first.is_visible(), look
        link.hover()
        assert until(page, lambda: link.evaluate("item => getComputedStyle(item, '::after').opacity") == "1"), look
        # The strip also says that it leaves the page, to eyes and to a screen reader.
        assert "↗" in link.evaluate("item => getComputedStyle(item, '::after').content"), look
        expect(link).to_have_accessible_name("CLI reference opens in a new tab")
        nav.get_by_role("button", name="Unfold the menu").click()
    page.evaluate("localStorage.setItem('bocker-look', 'lightsout')")
    page.reload()

    lines, elsewhere = [], []
    server = "{0.scheme}://{0.netloc}/".format(urlsplit(page.url))
    page.context.on("console", lambda line: lines.append(line.text))
    page.context.on("request", lambda request: None if request.url.startswith(server) else elsewhere.append(request.url))
    with page.context.expect_page() as opened:
        link.click()
    tour = opened.value
    # The page with the containers stays open behind it.
    expect(page.get_by_role("heading", name="Dashboard")).to_be_attached()
    expect(tour).to_have_url(f"{server}cli-tour")
    expect(tour.get_by_role("heading", level=1)).to_contain_text("bocker")
    assert tour.evaluate("window.opener") is None
    # The tab has the name of the link, and the help of the commands is one click away.
    expect(tour).to_have_title("Bocker CLI reference")
    tour.get_by_role("link", name="every command").click()
    expect(tour.get_by_role("heading", name="Every command and its help")).to_be_in_viewport()
    tour.go_back()
    # Its style and its script run.
    assert tour.evaluate("getComputedStyle(document.body).backgroundColor") == "rgb(0, 0, 0)"
    tour.get_by_role("tab").nth(1).click()
    expect(tour.get_by_role("tab").nth(1)).to_have_attribute("aria-selected", "true")
    tour.get_by_label("Search commands or flags").fill("--memory")
    tour.get_by_role("navigation").get_by_role("button", name="run", exact=True).click()
    expect(tour.get_by_label("Help text")).to_contain_text("bocker run --help")
    # The fonts are Bocker's own, and nothing comes from another website.
    fonts = "document.fonts.ready.then(() => [...document.fonts].filter((font) => font.status === 'loaded').map((font) => font.family.replaceAll('\"', '')).sort())"
    assert tour.evaluate(fonts) == ["JetBrains Mono", "Public Sans"], tour.evaluate(fonts)
    # A script that something else puts into the page doesn't run.
    tour.evaluate("""() => {
        const script = document.createElement('script');
        script.textContent = 'window.hacked = 1';
        document.body.append(script);
    }""")
    assert tour.evaluate("window.hacked") is None
    refused = [line for line in lines if "Security" in line]
    assert len(refused) == 1 and not elsewhere, (lines, elsewhere)
    tour.close()


PARTS = [part_reference, part_dashboard, part_diagnostics, part_containers, part_log, part_run, part_folders, part_images, part_networks, part_create, part_usage, part_events, part_menu, part_panes, part_shell, part_terminal, part_session]


def check_parts(source, launch, parts=PARTS, prepare=lambda page: None):
    with tempfile.TemporaryDirectory() as directory, sync_playwright() as playwright:
        env = {**os.environ, "BOCKER_HOME": f"{directory}/store", "HOME": directory}
        for name in ("BOCKER_HOST", "BOCKER_MACHINE_DRIVER"):
            env.pop(name, None)

        def start(port):
            command = [source, "ui", "--no-open", "--port", port]
            return subprocess.Popen(command, env=env, text=True, stdout=subprocess.PIPE)

        def read(process):
            return re.search(r"http://\S+", process.stdout.readline())[0]

        with start("0") as server:
            try:
                address = read(server)
                port = str(urlsplit(address).port)

                # Another address for the same server, as a second command gives.
                def again():
                    with start(port) as another:
                        return read(another)

                browser = launch(playwright)
                for part in parts:
                    page = browser.new_page()
                    prepare(page)
                    problems = []
                    page.on("pageerror", lambda error: problems.append(str(error)))
                    api = Answers(page)
                    page.goto(address)
                    expect(page.get_by_role("navigation")).to_be_visible()
                    with report(part.__name__):
                        if part is part_session:
                            part(page, api, again)
                        else:
                            part(page, api)
                        assert not problems, problems
                    for stream in api.held:
                        stream.abort()
                    page.unroute_all(behavior="ignoreErrors")
                    page.close()
                    address = again()
                browser.close()
            finally:
                server.kill()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("chromium", nargs="?")
    parser.add_argument("--webkit", action="store_true", help="use WebKit instead of Chromium")
    parser.add_argument("--screenshots", type=Path, help="keep pictures of the screens in this folder")
    options = parser.parse_args()
    if options.screenshots:
        options.screenshots.mkdir(parents=True, exist_ok=True)
    if options.webkit == bool(options.chromium):
        parser.error("pass a Chromium executable or --webkit")

    def launch(playwright):
        if options.webkit:
            return playwright.webkit.launch()
        return playwright.chromium.launch(executable_path=shutil.which(options.chromium) or options.chromium)

    with report("check"):
        check(options.binary.resolve(), launch, options.screenshots)
    with report("check_shell"):
        check_shell(options.binary.resolve(), launch, options.screenshots)
    check_parts(options.binary.resolve(), launch)
    finish()
    print("the browser interface works")
