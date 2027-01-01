"""Checks of the themes that the browser tests share."""

import re

from playwright.sync_api import expect

# The first is the default.
LOOKS = ("lightsout", "lightsout-green", "lightsout-mint", "evergreen", "panes")
SHOW_BOTH = "([look, theme]) => { Object.assign(document.documentElement.dataset, { look, theme }); }"
SHOW_LOOK = "look => { document.documentElement.dataset.look = look; }"

# The contrast of each visible text with the background behind it. The name in
# the header is large and bold, so WCAG AA asks for 3 there, not 4.5.
LOW_CONTRAST = """(text = 4.5) => {
  // A mix of two colors comes as `color(srgb .1 .2 .3)`.
  const rgb = (color) => color.match(/[\\d.]+/g).map((part, index) => part * (color.startsWith('color(') && index < 3 ? 255 : 1));
  const light = ([r, g, b]) => [r, g, b]
    .map((part) => part / 255)
    .map((part) => (part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4))
    .reduce((sum, part, index) => sum + part * [0.2126, 0.7152, 0.0722][index], 0);
  const behind = (node) => {
    for (; node; node = node.parentElement) {
      const color = rgb(getComputedStyle(node).backgroundColor);
      if (color[3] !== 0) return color;
    }
    return [255, 255, 255];
  };
  return [...document.querySelectorAll('body *')]
    .filter((node) => node.checkVisibility() && !node.matches(':disabled, option')
      && [...node.childNodes].some((child) => child.nodeType === 3 && child.data.trim()))
    .map((node) => {
      const [a, b] = [light(rgb(getComputedStyle(node).color)), light(behind(node))];
      return [(Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05), node.textContent.trim().slice(0, 40), node.closest('.brand-word') ? 3 : text];
    })
    .filter(([ratio, , least]) => ratio < least);
}"""


# The lines of high contrast that are too faint against what is beside them.
FAINT_EDGES = """() => {
  const probe = document.body.appendChild(document.createElement('i'));
  const light = (name) => {
    probe.style.color = `var(${name})`;
    const color = getComputedStyle(probe).color;
    return color.match(/[\\d.]+/g).slice(0, 3)
      .map((part) => (color.startsWith('color(') ? Number(part) : part / 255))
      .map((part) => (part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4))
      .reduce((sum, part, index) => sum + part * [0.2126, 0.7152, 0.0722][index], 0);
  };
  const faint = [];
  for (const line of ['--line', '--rule', '--field-line', '--bar-line', '--bar-control', '--current-line', '--danger-line', '--on-line', '--wait-line', '--focus', '--on', '--off', '--wait']) {
    for (const ground of ['--page', '--panel', '--field']) {
      const [a, b] = [light(line), light(ground)];
      const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
      if (ratio < 3) faint.push([line, ground, ratio]);
    }
  }
  probe.remove();
  return faint;
}"""


def show_theme(page, theme):
    """Show light or dark through the system's setting, and check that text is readable (WCAG AA) in every look."""
    page.emulate_media(color_scheme=theme)
    expect(page.locator("html")).to_have_attribute("data-theme", theme)
    for look in reversed(LOOKS):  # The page keeps the default.
        page.evaluate(SHOW_LOOK, look)
        assert page.evaluate(LOW_CONTRAST) == [], (look, theme)
        # High contrast: text has 7 (WCAG AAA), and every line has 3.
        page.evaluate("document.documentElement.dataset.contrast = 'high'")
        assert page.evaluate(LOW_CONTRAST, 7) == [], (look, theme, "high contrast")
        assert page.evaluate(FAINT_EDGES) == [], (look, theme, "high contrast")
        page.evaluate("document.documentElement.dataset.contrast = 'normal'")


def check_looks(page):
    """The settings switch between the looks, and the choice outlasts the page."""
    root = page.locator("html")
    settings = page.get_by_role("dialog", name="Settings")
    choice = lambda name: settings.get_by_role("radio", name=re.compile(f"^{name}(,|$)"))
    # Its own font arrives from the server, with the page's strict policy.
    fonts = {"lightsout": "Public Sans", "lightsout-green": "Public Sans", "lightsout-mint": "Public Sans", "evergreen": "Public Sans", "panes": "IBM Plex Mono"}

    token = lambda name: page.evaluate(f"getComputedStyle(document.documentElement).getPropertyValue('{name}')")

    expect(root).to_have_attribute("data-look", "lightsout")
    seen = set()
    brands = set()
    names = ("Lights Out", "Lights Out Green", "Lights Out Mint", "Evergreen", "Panes")
    for name, look in reversed(list(zip(names, LOOKS, strict=True))):
        page.get_by_role("button", name="Settings", exact=True).click()
        choice(name).check()
        expect(root).to_have_attribute("data-look", look)
        settings.get_by_role("button", name="Done").click()
        page.reload()
        expect(root).to_have_attribute("data-look", look)
        loaded = page.evaluate("font => document.fonts.load(`16px '${font}'`).then((found) => found.length)", fonts[look])
        assert loaded, fonts[look]
        seen.add(tuple(token(name) for name in ("--page", "--accent")))
        page.get_by_role("button", name="Settings", exact=True).click()
        expect(choice(name)).to_be_checked()
        settings.get_by_role("button", name="Done").click()
        brands.add(str([page.locator(part).first.bounding_box() for part in (".brand-icon", ".brand-word")]))
    assert len(seen) == len(LOOKS), seen
    # Only the colors of the brand change: it keeps its place, its size and its letters.
    assert len(brands) == 1, brands

    # The page fades to the next theme, unless the system asks for less motion.
    saved = page.evaluate("localStorage.getItem('bocker-theme')")
    page.evaluate("""() => {
      window.fades = 0;
      const start = document.startViewTransition.bind(document);
      document.startViewTransition = (change) => { window.fades += 1; return start(change); };
    }""")
    toggle = page.locator("[data-theme-toggle]")
    before = root.get_attribute("data-theme")
    after = "light" if before == "dark" else "dark"
    toggle.click()
    expect(root).to_have_attribute("data-theme", after)
    assert page.evaluate("window.fades") == 1
    page.emulate_media(reduced_motion="reduce")
    toggle.click()
    expect(root).to_have_attribute("data-theme", before)
    assert page.evaluate("window.fades") == 1
    page.emulate_media(reduced_motion="no-preference")
    # The button saved a choice: put the one from before back.
    page.evaluate("saved => localStorage.setItem('bocker-theme', saved ?? 'system')", saved)
    page.reload()
    expect(root).to_have_attribute("data-theme", before)

    # The green ones have no blue left, in light or in dark.
    before = root.get_attribute("data-theme")
    for theme in ("light", "dark"):
        for look, green in (("lightsout-green", "#c9f375"), ("lightsout-mint", "#6fe3d0")):
            page.evaluate(SHOW_BOTH, [look, theme])
            assert token("--accent") == token("--brand") == green, (look, theme)
    page.evaluate(SHOW_BOTH, ["lightsout", before])


def check_contrast_switch(page):
    """High contrast follows the system until the user chooses, and the choice outlasts the page."""
    root = page.locator("html")
    settings = page.get_by_role("dialog", name="Settings")
    switch = settings.get_by_role("switch", name="High contrast")
    expect(root).to_have_attribute("data-contrast", "normal")
    page.emulate_media(contrast="more")
    expect(root).to_have_attribute("data-contrast", "high")
    page.emulate_media(contrast="no-preference")
    expect(root).to_have_attribute("data-contrast", "normal")
    for state, press in (("high", switch.check), ("normal", switch.uncheck)):
        page.get_by_role("button", name="Settings", exact=True).click()
        press()
        expect(root).to_have_attribute("data-contrast", state)
        settings.get_by_role("button", name="Done").click()
        page.reload()
        expect(root).to_have_attribute("data-contrast", state)


def check_look_in_tabs(page):
    """Another open tab follows, and an unknown value is the default."""
    root = page.locator("html")
    tab = page.context.new_page()
    tab.goto(page.url)
    tab.evaluate("localStorage.setItem('bocker-look', 'panes')")
    expect(root).to_have_attribute("data-look", "panes")
    tab.evaluate("localStorage.setItem('bocker-look', 'constructor')")
    expect(root).to_have_attribute("data-look", "lightsout")
    tab.close()
