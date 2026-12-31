"""Checks of the themes that the browser tests share."""

import re

from playwright.sync_api import expect

# The first is the default.
LOOKS = ("lightsout", "lightsout-green", "evergreen", "panes")
SHOW_BOTH = "([look, theme]) => { Object.assign(document.documentElement.dataset, { look, theme }); }"
SHOW_LOOK = "look => { document.documentElement.dataset.look = look; }"

# The contrast of each visible text with the background behind it. The name in
# the header is large and bold, so WCAG AA asks for 3 there, not 4.5.
LOW_CONTRAST = """() => {
  const rgb = (color) => color.match(/[\\d.]+/g).map(Number);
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
      return [(Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05), node.textContent.trim().slice(0, 40), node.closest('.brand-word') ? 3 : 4.5];
    })
    .filter(([ratio, , least]) => ratio < least);
}"""


def show_theme(page, theme):
    """Show light or dark through the system's setting, and check that text is readable (WCAG AA) in every look."""
    page.emulate_media(color_scheme=theme)
    expect(page.locator("html")).to_have_attribute("data-theme", theme)
    for look in reversed(LOOKS):  # The page keeps the default.
        page.evaluate(SHOW_LOOK, look)
        assert page.evaluate(LOW_CONTRAST) == [], (look, theme)


def check_looks(page):
    """The settings switch between the looks, and the choice outlasts the page."""
    root = page.locator("html")
    settings = page.get_by_role("dialog", name="Settings")
    choice = lambda name: settings.get_by_role("radio", name=re.compile(f"^{name}(,|$)"))
    # Its own font arrives from the server, with the page's strict policy.
    fonts = {"lightsout": "Public Sans", "lightsout-green": "Public Sans", "evergreen": "IBM Plex Mono", "panes": "IBM Plex Mono"}

    token = lambda name: page.evaluate(f"getComputedStyle(document.documentElement).getPropertyValue('{name}')")

    expect(root).to_have_attribute("data-look", "lightsout")
    seen = set()
    names = ("Lights Out", "Lights Out Green", "Evergreen", "Panes")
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
    assert len(seen) == len(LOOKS), seen

    # Lights Out Green has no blue left, in light or in dark.
    before = root.get_attribute("data-theme")
    for theme in ("light", "dark"):
        page.evaluate(SHOW_BOTH, ["lightsout-green", theme])
        assert token("--accent") == token("--brand") == "#c9f375", theme
    page.evaluate(SHOW_BOTH, ["lightsout", before])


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
