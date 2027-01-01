---
version: alpha
name: "Bocker: Lights Out Green"
description: "Lights Out with a vivid lime green instead of the blue."
colors:
  primary: "#c9f375"
  light:
    page: "#fff"
    text: "#0f1419"
    muted: "#536471"
    panel: "#f7f9fa"
    line: "#d5dde2"
    rule: "#e3e9ed"
    field: "#fff"
    field-line: "#a9b7c0"
    placeholder: "#5f6f7a"
    raised: "#fff"
    hover: "#f0f5ea"
    selected: "#e6f8c6"
    selected-line: "#b5e05c"
    current: "#e6f8c6"
    current-line: "transparent"
    current-text: "#2f7600"
    danger: "#b42318"
    danger-line: "#dc9a93"
    danger-hover: "#fff1ef"
    focus: "#4a9e00"
    accent: "#c9f375"
    accent-hover: "#b9e563"
    on-accent: "#15251d"
    link: "#2f7600"
    icon: "#536471"
    bar: "transparent"
    bar-text: "#0f1419"
    bar-muted: "#536471"
    bar-line: "#d5dde2"
    bar-control: "#d5dde2"
    bar-hover: "#f0f5ea"
    bar-on: "#2c7a2c"
    brand: "#c9f375"
    brand-end: "#a5ea2e"
    shade: "#4f9a00"
    brand-shade: "#4f9a00"
    wordmark: "#4a9e00"
    glow: "rgb(201 243 117 / .35)"
    console: "#f7f9fa"
    console-text: "#0f1419"
    on: "#2c7a2c"
    on-line: "#b5d3b5"
    on-panel: "#f7f9fa"
    wait: "#a06a00"
    wait-line: "#e2c98d"
    wait-panel: "#fdf7e8"
    off: "#7a8a95"
  dark:
    page: "#000"
    text: "#e7e9ea"
    muted: "#93a6a9"
    panel: "#0a0a0b"
    line: "#2f3336"
    rule: "#202326"
    field: "#000"
    field-line: "#4a5157"
    placeholder: "#7f8d93"
    raised: "#16181c"
    hover: "#16181c"
    selected: "#1d2a0f"
    selected-line: "#3f5722"
    current: "#1d2a0f"
    current-line: "transparent"
    current-text: "#c9f375"
    danger: "#ff8a7a"
    danger-line: "#7d4038"
    danger-hover: "#2a1412"
    focus: "#c9f375"
    accent: "#c9f375"
    accent-hover: "#b9e563"
    on-accent: "#15251d"
    link: "#c9f375"
    icon: "#93a6a9"
    bar: "transparent"
    bar-text: "#e7e9ea"
    bar-muted: "#93a6a9"
    bar-line: "#2f3336"
    bar-control: "#2f3336"
    bar-hover: "#16181c"
    bar-on: "#9fd88a"
    brand: "#c9f375"
    brand-end: "#e7e9ea"
    shade: "#4f9a00"
    brand-shade: "#4f9a00"
    wordmark: "#c9f375"
    glow: "rgb(201 243 117 / .12)"
    console: "#0a0a0b"
    console-text: "#e7e9ea"
    on: "#9fd88a"
    on-line: "#2f3336"
    on-panel: "#0a0a0b"
    wait: "#e0b04c"
    wait-line: "#5c4a20"
    wait-panel: "#17130a"
    off: "#7a8a90"
typography:
  heading:
    fontFamily: Bricolage Grotesque
    fontWeight: 700
  body:
    fontFamily: Public Sans
    fontWeight: 400
  label:
    fontFamily: JetBrains Mono
    fontWeight: 400
  button:
    fontFamily: Public Sans
    fontSize: 0.85rem
    fontWeight: 650
  name:
    fontFamily: JetBrains Mono
    fontSize: 1.6rem
    fontWeight: 800
    lineHeight: 1
    letterSpacing: "-0.05em"
rounded:
  panel: 16px
  control: 11px
  mark: 9px
components:
  button-primary-light:
    backgroundColor: "{colors.light.accent}"
    textColor: "{colors.light.on-accent}"
    rounded: "{rounded.control}"
    typography: "{typography.button}"
  button-primary-dark:
    backgroundColor: "{colors.dark.accent}"
    textColor: "{colors.dark.on-accent}"
    rounded: "{rounded.control}"
    typography: "{typography.button}"
  button-primary-hover-light:
    backgroundColor: "{colors.light.accent-hover}"
    textColor: "{colors.light.on-accent}"
    rounded: "{rounded.control}"
    typography: "{typography.button}"
  button-primary-hover-dark:
    backgroundColor: "{colors.dark.accent-hover}"
    textColor: "{colors.dark.on-accent}"
    rounded: "{rounded.control}"
    typography: "{typography.button}"
  button-secondary-light:
    backgroundColor: "{colors.light.raised}"
    textColor: "{colors.light.link}"
    rounded: "{rounded.control}"
    typography: "{typography.button}"
  button-secondary-dark:
    backgroundColor: "{colors.dark.raised}"
    textColor: "{colors.dark.link}"
    rounded: "{rounded.control}"
    typography: "{typography.button}"
  button-danger-light:
    backgroundColor: "{colors.light.panel}"
    textColor: "{colors.light.danger}"
    rounded: "{rounded.control}"
    typography: "{typography.button}"
  button-danger-dark:
    backgroundColor: "{colors.dark.panel}"
    textColor: "{colors.dark.danger}"
    rounded: "{rounded.control}"
    typography: "{typography.button}"
  text-field-light:
    backgroundColor: "{colors.light.field}"
    textColor: "{colors.light.text}"
    rounded: "{rounded.control}"
  text-field-dark:
    backgroundColor: "{colors.dark.field}"
    textColor: "{colors.dark.text}"
    rounded: "{rounded.control}"
  selected-section-light:
    backgroundColor: "{colors.light.current}"
    textColor: "{colors.light.current-text}"
    rounded: "{rounded.control}"
  selected-section-dark:
    backgroundColor: "{colors.dark.current}"
    textColor: "{colors.dark.current-text}"
    rounded: "{rounded.control}"
---

# Lights Out Green

Read [DESIGN.md](DESIGN.md) first. It has what all five themes share, such as the logo, the contrast limits and how the page dims. This document has what makes Lights Out Green different.

## Overview

Lights Out Green is Lights Out with the lime green of Evergreen. The page, the grays, the type and the shapes are the same, so switching between the two changes only the color. It should feel fresh and electric, never dull.

## Colors

- **Lime** `#c9f375` is the brand color in light and in dark. It always carries dark ink, `#15251d`.
- **Links and selected text** on light use a deep green, `#2f7600`, because lime is too pale to read on white.
- **The name** starts in `#4a9e00` on light, and in lime on dark.
- **`shade`** is a saturated green. Lime goes toward it on a dimmed page, and keeps its color.

The colors above come from [`theme.css`](../../src/desktop/ui/theme.css). Change them there, then run `npm run themes:docs`.

## Typography

Headings use Bricolage Grotesque, text uses Public Sans, and small labels, commands and logs use JetBrains Mono.

## Elevation & Depth

There are no shadows. A soft lime glow sits behind the logo, in the top left corner, and fades out before it reaches the content. Panels differ from the page by a small step in lightness and a thin line. High contrast removes the glow.

## Shapes

Panels have corners of 16 px, buttons and fields 11 px, and the mark 9 px. Lines are 1 px.

## Components

The main button is filled lime with dark ink, in light and in dark. The selected section has a pale lime fill and deep green text.

## Do's and Don'ts

- **Do** keep the greens vivid. When a green looks dull, raise its saturation before its lightness.
- **Do** use dark ink on every lime surface.
- **Don't** leave any blue in this theme, in light or in dark.
- **Don't** use lime for text on a light page.
