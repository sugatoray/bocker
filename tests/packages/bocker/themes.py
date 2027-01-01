"""Checks of the themes that the browser tests share."""

import re

from playwright.sync_api import expect

# The first is the default.
LOOKS = ("lightsout", "lightsout-green", "lightsout-mint", "evergreen", "panes")
SHOW_BOTH = "([look, theme]) => { Object.assign(document.documentElement.dataset, { look, theme }); }"
# The softest, the strongest and the usual amount of contrast.
LEVELS = (0, 1, 0.5)
SHOW_LEVEL = """level => {
  document.documentElement.style.setProperty('--contrast', level);
  document.documentElement.setAttribute('data-tone', '');
}"""
# How much a light page is dimmed: half, all the way, and not at all.
DIMS = (0.5, 1, 0)
SHOW_DIM = """dim => {
  document.documentElement.style.setProperty('--dim', dim);
  document.documentElement.toggleAttribute('data-dim', dim > 0);
  document.documentElement.setAttribute('data-tone', '');
}"""
# How light the page and the filled controls are, from 0 to 1, close to how the eye sees it.
LIGHTNESS = """() => {
  const probe = document.body.appendChild(document.createElement('i'));
  const found = ['--page', '--panel', '--field', '--raised', '--hover', '--accent', '--brand', '--brand-end', '--selected', '--current'].map((name) => {
    probe.style.color = `var(${name})`;
    const color = getComputedStyle(probe).color;
    const [r, g, b] = color.match(/[\\d.]+/g).slice(0, 3)
      .map((part) => (color.startsWith('color(') ? Number(part) : part / 255))
      .map((part) => (part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4));
    return Math.cbrt(r * 0.2126 + g * 0.7152 + b * 0.0722);
  });
  probe.remove();
  return found;
}"""
# The colors of some tokens, as red, green and blue from 0 to 1.
COLORS = """(names) => {
  const probe = document.body.appendChild(document.createElement('i'));
  const found = names.map((name) => {
    probe.style.color = `var(${name})`;
    const color = getComputedStyle(probe).color;
    return color.match(/[\\d.]+/g).slice(0, 3).map((part) => (color.startsWith('color(') ? Number(part) : part / 255));
  });
  probe.remove();
  return found;
}"""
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


# The lines of high contrast that are too faint against what is beside them. When
# the user makes it softer, only what they can press or fill in needs its line.
FAINT_EDGES = """(softer) => {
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
    if (softer && ['--line', '--rule', '--bar-line'].includes(line)) continue;
    for (const ground of ['--page', '--panel', '--field']) {
      const [a, b] = [light(line), light(ground)];
      const ratio = (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
      if (ratio < 3) faint.push([line, ground, ratio]);
    }
  }
  probe.remove();
  return faint;
}"""


def until(page, ready, seconds=5):
    """Waits until `ready` gives something true, and returns its last answer."""
    for _ in range(seconds * 20):
        if found := ready():
            return found
        page.wait_for_timeout(50)
    return ready()


def still(page):
    """Waits until nothing slides or fades anymore, on a slow computer too."""
    page.evaluate("""async () => {
      const frame = () => new Promise((done) => requestAnimationFrame(done));
      await frame();
      await frame();
      const moving = document.getAnimations().filter(({ effect }) => effect.getComputedTiming().endTime !== Infinity);
      await Promise.allSettled(moving.map(({ finished }) => finished));
      await frame();
    }""")


def show_theme(page, theme):
    """Show light or dark through the system's setting, and check that text is readable (WCAG AA) in every look."""
    page.emulate_media(color_scheme=theme)
    expect(page.locator("html")).to_have_attribute("data-theme", theme)
    for look in reversed(LOOKS):  # The page keeps the default.
        page.evaluate(SHOW_LOOK, look)
        for dim in DIMS if theme == "light" else (0,):
            page.evaluate(SHOW_DIM, dim)
            where = (look, theme, "dim", dim)
            for level in LEVELS:
                page.evaluate(SHOW_LEVEL, level)
                assert page.evaluate(LOW_CONTRAST) == [], (*where, "contrast", level)
            # High contrast: text has 7 (WCAG AAA), and every line has 3, unless the user makes it softer.
            page.evaluate("document.documentElement.dataset.contrast = 'high'")
            for level in LEVELS:
                page.evaluate(SHOW_LEVEL, level)
                assert page.evaluate(LOW_CONTRAST, 7 if level else 4.5) == [], (*where, "high contrast", level)
                assert page.evaluate(FAINT_EDGES, not level) == [], (*where, "high contrast", level)
            page.evaluate("document.documentElement.dataset.contrast = 'normal'")


def vivid(color):
    return (max(color) - min(color)) / max(color)


def check_brand(page):
    """The mark [_] has dark ink in every look, and the name fades from the brand color into the text."""
    root = page.locator("html")
    before = root.get_attribute("data-theme")
    glows = set()
    for theme in ("light", "dark"):
        for look in LOOKS:
            page.evaluate(SHOW_BOTH, [look, theme])
            mark, ink, fade = page.evaluate("""() => {
              const style = (name, part) => getComputedStyle(document.querySelector(name), part);
              return [style('.brand-icon', '::before').content, style('.brand-icon').color, style('.brand-word span').backgroundImage];
            }""")
            assert (mark, ink) == ('"[_]"', "rgb(7, 26, 29)"), (look, theme)
            first, last = re.findall(r"rgb\([^)]*\)", fade)
            assert first != last == page.evaluate("getComputedStyle(document.querySelector('.brand')).color"), (look, theme, fade)
            if look.startswith("lightsout"):
                glows.add((theme, page.evaluate("getComputedStyle(document.documentElement).backgroundImage")))
    # Each Lights Out has the glow of its own color.
    assert len(glows) == 6, glows
    page.evaluate(SHOW_BOTH, [LOOKS[0], before])


def check_dimmed_colors(page):
    """On the dimmest page the colors keep their hue, and nothing stays bright white."""
    names = ["--accent", "--brand", "--link", "--danger", "--on"]
    for look in reversed(LOOKS):
        page.evaluate(SHOW_LOOK, look)
        page.evaluate(SHOW_DIM, 0)
        lit = dict(zip(names, page.evaluate(COLORS, names), strict=True))
        page.evaluate(SHOW_DIM, 1)
        dimmed = dict(zip(names, page.evaluate(COLORS, names), strict=True))
        for name in names:
            assert vivid(dimmed[name]) > vivid(lit[name]) * 0.9, (look, name, "is dull")
            assert max(dimmed[name]) > max(lit[name]) * 0.6, (look, name, "is nearly black")
    # Lights Out is the look now. Gray text and links get darker too, the glow fainter, and the browser's own controls dimmer.
    muted, link, button, ground = page.evaluate(COLORS, ["--muted", "--link", "--on-accent", "--page"])
    assert button == ground
    parts = """() => {
      const choice = document.body.appendChild(Object.assign(document.createElement('input'), { type: 'radio' }));
      const found = [getComputedStyle(document.documentElement).backgroundImage, getComputedStyle(choice).filter];
      choice.remove();
      return found;
    }"""
    glow, control = page.evaluate(parts)
    assert control == "brightness(0.84)"
    page.evaluate("document.documentElement.dataset.contrast = 'high'")
    assert page.evaluate(COLORS, ["--on-accent"]) == [[1, 1, 1]]
    page.evaluate("document.documentElement.dataset.contrast = 'normal'")
    page.evaluate(SHOW_DIM, 0)
    assert page.evaluate(parts)[0] != glow
    assert page.evaluate(parts)[1] == "none"
    for dimmed, lit in zip((muted, link), page.evaluate(COLORS, ["--muted", "--link"]), strict=True):
        assert max(dimmed) < max(lit) * 0.8


def check_contrast_amount(page):
    """With high contrast off, the slider makes gray text and lines stronger, or lines fainter."""
    names = ["--muted", "--line", "--link", "--page"]
    far = lambda color, ground: sum(abs(a - b) for a, b in zip(color, ground, strict=True))
    before = page.locator("html").get_attribute("data-theme")
    for theme in ("light", "dark"):
        for look in LOOKS:
            page.evaluate(SHOW_BOTH, [look, theme])
            seen = {}
            for level in LEVELS:
                page.evaluate(SHOW_LEVEL, level)
                *colors, ground = page.evaluate(COLORS, names)
                seen[level] = [far(color, ground) for color in colors]
            soft, strong, usual = (seen[level] for level in LEVELS)
            assert all(a > b + 0.05 for a, b in zip(strong, usual, strict=True)), (look, theme, seen)
            assert soft[1] < usual[1] - 0.05, (look, theme, seen)
            assert soft[0] >= usual[0] - 0.01, (look, theme, seen)
    page.evaluate(SHOW_BOTH, [LOOKS[0], before])


def brand_place(page):
    return str([page.locator(part).first.bounding_box() for part in (".brand-icon", ".brand-word")])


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
        brands.add(brand_place(page))
    assert len(seen) == len(LOOKS), seen
    # Only the colors of the brand change: it keeps its place, its size and its letters.
    assert len(brands) == 1, brands

    # The page fades to the next theme, unless the system asks for less motion.
    saved = page.evaluate("localStorage.getItem('bocker-theme')")
    page.evaluate("""() => {
      window.fades = 0;
      const start = document.startViewTransition.bind(document);
      document.startViewTransition = (change) => {
        window.fades += 1;
        const fade = start(change);
        window.longest = fade.ready.then(() => Math.max(...document.getAnimations()
          .filter(({ effect }) => effect.pseudoElement?.match(/^::view-transition-(old|new)/))
          .map(({ effect }) => effect.getTiming().duration)));
        return fade;
      };
    }""")
    toggle = page.locator("[data-theme-toggle]")
    before = root.get_attribute("data-theme")
    after = "light" if before == "dark" else "dark"
    toggle.click()
    expect(root).to_have_attribute("data-theme", after)
    assert page.evaluate("window.fades") == 1
    assert page.evaluate("window.longest") == 200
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
        # The choices are in two columns, so that the dialog fits the window.
        first, second = [settings.get_by_role("radio", name=name, exact=True).bounding_box() for name in ("Lights Out", "Lights Out Green")]
        assert first["y"] == second["y"], (first, second)
        # WebKit can give the legend of a grid a cell of its own, which shifts the
        # choices by one. So no legend is in a grid.
        boxes = settings.locator("legend").evaluate_all("legends => legends.map(legend => getComputedStyle(legend.parentElement).display)")
        assert boxes and set(boxes) == {"block"}, boxes
        settings.get_by_role("button", name="Done").click()
        page.reload()
        expect(root).to_have_attribute("data-contrast", state)

    # The slider sets the amount at once, and is remembered. It works with high
    # contrast off and on, and never moves that switch.
    slider = settings.get_by_role("slider", name="Amount of contrast")
    line = lambda: page.evaluate("getComputedStyle(document.querySelector('.topbar')).borderBottomColor")
    thick = lambda: page.evaluate("getComputedStyle(document.querySelector('.topbar')).borderBottomWidth")
    brands = set()
    for state in ("normal", "high"):
        page.evaluate("state => localStorage.setItem('bocker-contrast', state)", state)
        page.reload()
        lines = [line()]
        for key, value in (("Home", "0"), ("ArrowRight", "10"), ("End", "100")):
            page.get_by_role("button", name="Settings", exact=True).click()
            slider.press(key)
            expect(slider).to_have_value(value)
            expect(root).to_have_attribute("data-contrast", state)
            expect(switch).to_be_checked(checked=state == "high")
            lines.append(line())
            brands.add(brand_place(page))
            assert thick() == ("2px" if (state, value) == ("high", "100") else "1px"), (state, value)
            page.reload()
            assert line() == lines[-1]
            expect(root).to_have_attribute("data-contrast", state)
        assert len(set(lines)) == 4, (state, lines)
        page.evaluate("localStorage.removeItem('bocker-contrast-level')")
    # A thicker line under the header doesn't move the brand.
    assert len(brands) == 1, brands
    page.evaluate("localStorage.removeItem('bocker-contrast-level'); localStorage.setItem('bocker-contrast', 'normal')")
    page.reload()
    expect(root).to_have_attribute("data-contrast", "normal")


def check_brightness(page):
    """A slider dims the light page only, at once, and is remembered."""
    root = page.locator("html")
    settings = page.get_by_role("dialog", name="Settings")
    slider = settings.get_by_role("slider", name="Brightness of the light page")
    opened = page.get_by_role("button", name="Settings", exact=True)
    color = lambda: page.evaluate("getComputedStyle(document.documentElement).backgroundColor")
    saved = page.evaluate("localStorage.getItem('bocker-theme')")
    page.evaluate("localStorage.setItem('bocker-theme', 'dark')")
    page.reload()
    dark = color()
    opened.click()
    expect(slider).to_be_hidden()
    settings.get_by_role("radio", name="Light", exact=True).check()
    expect(slider).to_have_value("100")
    colors = [color()]
    for key, value in (("ArrowLeft", "90"), ("Home", "0")):
        slider.press(key)
        expect(slider).to_have_value(value)
        expect(root).to_have_attribute("data-theme", "light")
        colors.append(color())
    assert len(set(colors)) == 3, colors
    page.reload()
    assert color() == colors[-1]
    # In every look, what has the brand color gets darker by about as much as the page.
    for look in reversed(LOOKS):
        page.evaluate(SHOW_LOOK, look)
        lit, half, dimmed = [page.evaluate(SHOW_DIM, dim) or page.evaluate(LIGHTNESS) for dim in (0, 0.5, 1)]
        for dim, now in ((0.5, half), (1, dimmed)):
            least, *others = [after / before for before, after in zip(lit, now, strict=True)]
            assert all(abs(other - least) < 0.07 for other in others), (look, dim, least, others)
    check_dimmed_colors(page)
    opened.click()
    expect(slider).to_have_value("0")
    settings.get_by_role("radio", name="Dark", exact=True).check()
    expect(root).to_have_attribute("data-theme", "dark")
    assert color() == dark
    page.evaluate("""saved => {
      localStorage.removeItem('bocker-brightness');
      localStorage.setItem('bocker-theme', saved ?? 'system');
    }""", saved)
    page.reload()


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
