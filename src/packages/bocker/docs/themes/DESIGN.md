---
version: alpha
name: Bocker
description: "What the five themes of Bocker share, in `bocker ui`, the registry dashboard and the banners."
omitted:
  - section: colors
    reason: Each theme has its own colors. See the DESIGN file of the theme.
typography:
  name:
    fontFamily: JetBrains Mono
    fontSize: 1.6rem
    fontWeight: 800
    lineHeight: 1
    letterSpacing: "-0.05em"
motion:
  theme-switch:
    duration: 200ms
components:
  brand-name:
    typography: "{typography.name}"
  brand-mark:
    size: 36px
  icon-button:
    size: 40px
---

# The design of Bocker

These documents say how Bocker looks and why, for people and for coding agents. They follow the [DESIGN.md format](https://github.com/google-labs-code/design.md).

| Theme | In one line |
| --- | --- |
| [Lights Out](DESIGN_lightsout.md) (the default) | Pure black or plain white, neutral grays and one blue |
| [Lights Out Green](DESIGN_lightsout-green.md) | Lights Out with a vivid lime green |
| [Lights Out Mint](DESIGN_lightsout-mint.md) | Lights Out with a soft mint green |
| [Evergreen](DESIGN_evergreen.md) | Warm forest green with lime |
| [Panes](DESIGN_panes.md) | A terminal dashboard in yellow and teal, with keyboard shortcuts |

Open [`mockup.html`](mockup.html) in a browser to try every theme. It is the real interface with sample data, in one file that works without a network.

## Overview

Bocker gives people a choice of themes, and switching between them never jolts. Five ideas hold them together:

- **Freedom of choice.** No theme is the "real" one. Each works in light and in dark, and has every feature, except the keyboard shortcuts of Panes.
- **One brand.** The logo and the name keep their shape, size and place. Only their colors change.
- **One color family for each theme.** Light and dark use the same brand color, or two tones of it.
- **Quiet and premium.** One accent, thin lines, plenty of space. Color marks what matters.
- **Readable by everyone.** A color that fails the contrast limits below is not an option, however good it looks.

The same themes dress `bocker ui`, the dashboard of `bocker registry serve` and the [banners](../banner/README.md).

## Colors

Colors are tokens in [`theme.css`](../../src/desktop/ui/theme.css), which sets each one for every theme, in light and in dark. Name the role of a color, never the color itself:

| Tokens | Role |
| --- | --- |
| `page`, `panel`, `field`, `raised`, `hover` | Surfaces |
| `text`, `muted`, `placeholder`, `icon` | Text and icons |
| `accent`, `accent-hover`, `on-accent` | The main button, and the text on it |
| `link`, `focus` | The brand color, dark or light enough for text and for the focus ring |
| `selected`, `current` and their `-line` and `-text` | What the user chose |
| `brand`, `brand-end`, `wordmark`, `glow` | The logo, and the light behind it |
| `on`, `wait`, `off`, `danger` | The state of a container, and actions that delete |
| `console`, `console-text` | Commands, logs and the shell: the same as a panel |
| `line`, `rule`, `field-line` | Lines around parts, between rows and around fields |
| `shade`, `brand-shade` | The deep tone that the brand color goes toward on a dimmed page |

### Contrast

| Setting | Text | Buttons and fields | Other lines |
| --- | --- | --- | --- |
| Normal, at every step of the slider | 4.5:1 (WCAG AA) | | |
| High contrast | 7:1 (WCAG AAA) | 3:1 | 3:1 |
| High contrast, at its softest | 4.5:1 | 3:1 | Fainter |

- The name in the logo is large and bold, so it needs 3:1.
- High contrast follows the system until the user chooses. At its strongest, its lines are 2 px.
- The slider for the amount of contrast works with high contrast off or on, and never moves that switch. The middle is the theme's own look.
- With high contrast off, the upper half makes gray text, colored text and lines stronger. The lower half makes only lines fainter, because softer text would get hard to read. The logo stays as it is.
- High contrast never uses color alone. A bar also marks the selected section.

### The dimmer light page

A slider dims light mode. Everything settles together, as under a softer lamp:

- Surfaces get a little of the text's color.
- Filled parts in the brand color go toward `shade`, by about as much as the page gets darker. They don't go toward gray, which looks dull.
- Colored text and icons keep their hue and get darker, to stay readable.
- The glow fades, and the browser's own radio buttons and checkboxes dim too.

Dark mode doesn't change, and hides the slider.

## Typography

- The name is always JetBrains Mono, weight 800, in lowercase.
- Every font is served by Bocker itself, so the pages work without a network and tell nobody about the visit.
- The theme chooses the other fonts.

## Layout

- The top bar has the logo on the left, and the state of the VM, the light or dark button and the gear on the right.
- The menu on the left folds to a strip of icons, 76 px wide, or of numbers in Panes. Each name then shows on hover and on focus. The browser remembers it.
- A link in the menu that leaves the page, such as the CLI reference, opens in a new tab and has a small arrow, also beside its name in the folded menu. It is no section, so Panes gives it no number. The new tab has the name of the link as its title.
- The version stands beside the name, small and in the muted color, on the same line. It is a link to Diagnostics. It has the same place and size in every theme.
- The VM shell fills the window, so that the page never scrolls behind it.
- A page that asks for one thing first, such as the sign-in of My registry, is a card in the middle with one wide main button. Steps for a terminal stay behind a help button and open beside the form, and the form doesn't move up or down. The card has the same size in every theme, with its title inside. In Panes the card takes the place of the frame of the section.
- Settings are behind the gear. Their choices are in two columns, so that the dialog fits a laptop screen.
- What the user presses most has a height of at least 38 px, and choices in a dialog 44 px.

## Shapes

The mark is a rounded square with `[_]` in it: two brackets and a cursor. Its ink is always dark, `#071a1d`, and its fill is always bright, on light pages too.

## Motion

- The page fades from one theme to the next in 0.2 seconds.
- There is no fade for people who asked their system for less motion, while a slider moves, or when the change came from another tab.

## Components

- **The logo** is the mark, then the name. The first letters of the name have the brand color, and the "o" fades into the text color.
- **The main button** is filled with `accent`. A screen has one.
- **Secondary buttons** have a thin line and text in `link`.
- **Buttons that delete** have a thin red line and red text. They are never filled.
- **The VM shell** is a panel with a slim bar: a dot, a name, one menu for its colors and two quiet buttons. It matches the theme, and `terminal-colors.js` takes its colors from the tokens. Only yellow, blue, magenta and cyan have values of their own there.
- **States** have a dot and a word, never a color alone.
- **A text to copy**, such as the report of Diagnostics, is on show in full before the user copies it. The page shows exactly what it copies, with personal details hidden until the user asks for them. The button says that it worked.

## Try an idea

[`mockup/`](mockup) has the parts of the mockup that are not in Bocker. Use it to build a new design in small steps:

1. Run `npm ci` once, at the repository root.
2. Put the idea in [`mockup/ideas.css`](mockup/ideas.css) or [`mockup/ideas.js`](mockup/ideas.js). Both come after the interface, so they win, and Bocker itself doesn't change.
3. If the idea needs other containers, images or answers, change [`mockup/sample-data.js`](mockup/sample-data.js).
4. Run `npm run mockup`, and reload `mockup.html`.
5. When the idea is good, write its check, move it to `src/desktop/ui/`, and empty the two files again. Run `npm run mockup` once more.

After every change to the interface, run `npm run mockup`. `npm test` fails while the mockup differs from the interface, and `make test-ui` clicks through it.

## Do's and Don'ts

- **Do** add a new color token to every theme, in light and in dark, and to the two lists of the dimmer page in `theme.css`.
- **Do** write the check first. The browser checks are in [`themes.py`](../../../../../tests/packages/bocker/themes.py).
- **Do** run `npm run themes:docs` after you change a color.
- **Don't** put a color outside `theme.css`, except for the four of the shell.
- **Don't** change the shape, size or place of the logo in one theme only.
- **Don't** use color as the only sign of something.
