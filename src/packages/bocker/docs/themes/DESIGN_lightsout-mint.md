---
version: alpha
name: "Bocker: Lights Out Mint"
description: "Lights Out with a soft mint green instead of the blue."
colors:
  primary: "#6fe3d0"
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
    hover: "#eaf5f3"
    selected: "#d8f6f0"
    selected-line: "#93dccf"
    current: "#d8f6f0"
    current-line: "transparent"
    current-text: "#0a6b62"
    danger: "#b42318"
    danger-line: "#dc9a93"
    danger-hover: "#fff1ef"
    focus: "#0a8577"
    accent: "#6fe3d0"
    accent-hover: "#3ccfb8"
    on-accent: "#071a1d"
    link: "#0a6b62"
    icon: "#536471"
    bar: "transparent"
    bar-text: "#0f1419"
    bar-muted: "#536471"
    bar-line: "#d5dde2"
    bar-control: "#d5dde2"
    bar-hover: "#eaf5f3"
    bar-on: "#2c7a2c"
    brand: "#6fe3d0"
    brand-end: "#3ccfb8"
    shade: "#009c8a"
    brand-shade: "#009c8a"
    wordmark: "#0a8577"
    glow: "rgb(60 207 184 / .25)"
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
    selected: "#0a2a26"
    selected-line: "#1c5a50"
    current: "#0a2a26"
    current-line: "transparent"
    current-text: "#6fe3d0"
    danger: "#ff8a7a"
    danger-line: "#7d4038"
    danger-hover: "#2a1412"
    focus: "#6fe3d0"
    accent: "#6fe3d0"
    accent-hover: "#3ccfb8"
    on-accent: "#071a1d"
    link: "#6fe3d0"
    icon: "#93a6a9"
    bar: "transparent"
    bar-text: "#e7e9ea"
    bar-muted: "#93a6a9"
    bar-line: "#2f3336"
    bar-control: "#2f3336"
    bar-hover: "#16181c"
    bar-on: "#9fd88a"
    brand: "#6fe3d0"
    brand-end: "#3ccfb8"
    shade: "#009c8a"
    brand-shade: "#009c8a"
    wordmark: "#6fe3d0"
    glow: "rgb(60 207 184 / .14)"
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

# Lights Out Mint

Read [DESIGN.md](DESIGN.md) first. It has what all five themes share, such as the logo, the contrast limits and how the page dims. This document has what makes Lights Out Mint different.

## Overview

Lights Out Mint is Lights Out with a soft mint. It is the most soothing of the five: cool and quiet, with the same neutral page. The page, the grays, the type and the shapes are those of Lights Out.

## Colors

- **Mint** `#6fe3d0` is the brand color in light and in dark. It carries dark ink, `#071a1d`.
- **The mark** goes from mint to a deeper `#3ccfb8`, the same in light and in dark.
- **Links and selected text** on light use a deep teal green, `#0a6b62`.
- **`shade`** is a clear teal green. It is light enough that the dark ink on a hovered button keeps 7:1 in high contrast on the dimmest page.

The colors above come from [`theme.css`](../../src/desktop/ui/theme.css). Change them there, then run `npm run themes:docs`.

## Typography

Headings use Bricolage Grotesque, text uses Public Sans, and small labels, commands and logs use JetBrains Mono.

## Elevation & Depth

There are no shadows. A soft mint glow sits behind the logo, in the top left corner, and fades out before it reaches the content. Panels differ from the page by a small step in lightness and a thin line. High contrast removes the glow.

## Shapes

Panels have corners of 16 px, buttons and fields 11 px, and the mark 9 px. Lines are 1 px.

## Components

The main button is filled mint with dark ink, and gets deeper under the pointer. The selected section has a pale mint fill and deep teal text.

## Do's and Don'ts

- **Do** keep mint and its deeper tone together, as in the mark.
- **Do** use dark ink on every mint surface.
- **Don't** leave any blue from Lights Out in this theme.
- **Don't** mix it with the lime of the other green themes.
