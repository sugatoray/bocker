---
version: alpha
name: "Bocker: Evergreen"
description: "Warm forest green with lime, for people who want color in the page itself."
colors:
  primary: "#c9f375"
  light:
    page: "#f3f6f1"
    text: "#17241c"
    muted: "#526257"
    panel: "#fff"
    line: "#dae3d9"
    rule: "#e6ece4"
    field: "#fff"
    field-line: "#c3d0c2"
    placeholder: "#67786b"
    raised: "#f6f9f4"
    hover: "#e9f2e3"
    selected: "#e7f2dc"
    selected-line: "#c3d9b2"
    current: "#e7f2dc"
    current-line: "#c3d9b2"
    current-text: "#17241c"
    danger: "#952b23"
    danger-line: "#e4beb9"
    danger-hover: "#fff2ef"
    focus: "#347a4b"
    accent: "#c9f375"
    accent-hover: "#b9e563"
    on-accent: "#15251d"
    link: "#235735"
    icon: "#567d5d"
    bar: "transparent"
    bar-text: "#17241c"
    bar-muted: "#526257"
    bar-line: "#dae3d9"
    bar-control: "#c3d0c2"
    bar-hover: "#e9f2e3"
    bar-on: "#3f8f54"
    brand: "#c9f375"
    brand-end: "#b4dd8a"
    shade: "#4f9a00"
    brand-shade: "#4f9a00"
    wordmark: "#347a4b"
    console: "#15251d"
    console-text: "#e8f6e6"
    on: "#3f8f54"
    on-line: "#a9cf9f"
    on-panel: "#edf7e6"
    wait: "#b07d12"
    wait-line: "#e2c98d"
    wait-panel: "#fdf7e8"
    off: "#8a998d"
  dark:
    page: "#101a14"
    text: "#e3ede4"
    muted: "#a2b5a7"
    panel: "#18251d"
    line: "#2f4236"
    rule: "#26362c"
    field: "#111c15"
    field-line: "#46604f"
    placeholder: "#8fa396"
    raised: "#203027"
    hover: "#26392d"
    selected: "#2b4330"
    selected-line: "#4f7352"
    current: "#2b4330"
    current-line: "#4f7352"
    current-text: "#e3ede4"
    danger: "#ff9d92"
    danger-line: "#7a433d"
    danger-hover: "#3a2220"
    focus: "#c9f375"
    accent: "#c9f375"
    accent-hover: "#b9e563"
    on-accent: "#15251d"
    link: "#b4dd8a"
    icon: "#8db594"
    bar: "transparent"
    bar-text: "#e3ede4"
    bar-muted: "#a2b5a7"
    bar-line: "#2f4236"
    bar-control: "#46604f"
    bar-hover: "#26392d"
    bar-on: "#6cc583"
    brand: "#c9f375"
    brand-end: "#b4dd8a"
    shade: "#4f9a00"
    brand-shade: "#4f9a00"
    wordmark: "#c9f375"
    console: "#0a110d"
    console-text: "#e8f6e6"
    on: "#6cc583"
    on-line: "#3f6b48"
    on-panel: "#1b3022"
    wait: "#e0b04c"
    wait-line: "#6d5a2c"
    wait-panel: "#2d2716"
    off: "#8a998d"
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
  panel: 14px
  control: 10px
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

# Evergreen

Read [DESIGN.md](DESIGN.md) first. It has what all five themes share, such as the logo, the contrast limits and how the page dims. This document has what makes Evergreen different.

## Overview

Evergreen was the first look of Bocker. The page itself has color: a pale sage in the light, and a deep forest green in the dark. Lime lights up the main action. It should feel warm, natural and settled.

## Colors

- **Forest and sage** fill the page: `#f3f6f1` on light and `#101a14` on dark. Grays are green too, so nothing looks cold.
- **Lime** `#c9f375` is the brand color in light and in dark, with dark ink `#15251d`.
- **Panels** are white on light, so they lift off the sage.
- **The name** starts in a forest green, `#347a4b`, on light.
- **`shade`** is the same saturated green as in Lights Out Green.

The colors above come from [`theme.css`](../../src/desktop/ui/theme.css). Change them there, then run `npm run themes:docs`.

## Typography

Headings use Bricolage Grotesque, text uses Public Sans, and small labels, commands and logs use JetBrains Mono.

## Elevation & Depth

There are no shadows and no glow. Depth comes from the color of the surfaces: white panels on a sage page, or lighter green panels on a dark green one. Commands and logs stay dark on the light page too.

## Shapes

Panels have corners of 14 px, buttons and fields 10 px, and the mark 9 px. Lines are 1 px.

## Components

The main button is filled lime with dark ink. The selected section has a pale green fill, a thin green line and text in the normal text color.

## Do's and Don'ts

- **Do** tint every neutral with green.
- **Do** keep commands and logs on a dark forest background.
- **Don't** use a pure gray or a pure black.
- **Don't** add a glow. It belongs to the Lights Out themes.
