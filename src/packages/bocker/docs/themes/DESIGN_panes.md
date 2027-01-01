---
version: alpha
name: "Bocker: Panes"
description: "A terminal dashboard: framed panes, one monospaced font, yellow and keyboard shortcuts."
colors:
  primary: "#ffd633"
  light:
    page: "#eef6f4"
    text: "#0b3238"
    muted: "#47696d"
    panel: "#eef6f4"
    line: "#8fb1b1"
    rule: "#c5d8d6"
    field: "#fff"
    field-line: "#6f9494"
    placeholder: "#55767a"
    raised: "#eef6f4"
    hover: "#dcebe8"
    selected: "#d3e6e2"
    selected-line: "#8fb1b1"
    current: "#ffd633"
    current-line: "transparent"
    current-text: "#06262b"
    danger: "#a8301d"
    danger-line: "#8fb1b1"
    danger-hover: "#f7e4df"
    focus: "#a06a00"
    accent: "#ffd633"
    accent-hover: "#ffe14d"
    on-accent: "#06262b"
    link: "#875a00"
    icon: "#47696d"
    bar: "transparent"
    bar-text: "#0b3238"
    bar-muted: "#47696d"
    bar-line: "#8fb1b1"
    bar-control: "#8fb1b1"
    bar-hover: "#dcebe8"
    bar-on: "#0a6b45"
    brand: "#ffe14d"
    brand-end: "#ffc61a"
    shade: "#a87c00"
    brand-shade: "#a87c00"
    wordmark: "#b87d00"
    console: "#eef6f4"
    console-text: "#0b3238"
    on: "#0a6b45"
    on-line: "#8fb1b1"
    on-panel: "#eef6f4"
    wait: "#7a5200"
    wait-line: "#7a5200"
    wait-panel: "#eef6f4"
    off: "#6f9494"
  dark:
    page: "#06262b"
    text: "#dcf2ee"
    muted: "#8fb8b8"
    panel: "#06262b"
    line: "#33666b"
    rule: "#1b484d"
    field: "#041d21"
    field-line: "#4a8387"
    placeholder: "#8fb8b8"
    raised: "#06262b"
    hover: "#113d43"
    selected: "#123f45"
    selected-line: "#33666b"
    current: "#ffe14d"
    current-line: "transparent"
    current-text: "#06262b"
    danger: "#ff9c8a"
    danger-line: "#33666b"
    danger-hover: "#362b2f"
    focus: "#ffe14d"
    accent: "#ffe14d"
    accent-hover: "#fff09a"
    on-accent: "#06262b"
    link: "#ffe14d"
    icon: "#8fb8b8"
    bar: "transparent"
    bar-text: "#dcf2ee"
    bar-muted: "#8fb8b8"
    bar-line: "#33666b"
    bar-control: "#33666b"
    bar-hover: "#113d43"
    bar-on: "#6fe3b4"
    brand: "#ffe14d"
    brand-end: "#f5edc0"
    shade: "#a87c00"
    brand-shade: "#a87c00"
    wordmark: "#ffe14d"
    console: "#06262b"
    console-text: "#dcf2ee"
    on: "#6fe3b4"
    on-line: "#33666b"
    on-panel: "#06262b"
    wait: "#ffe14d"
    wait-line: "#ffe14d"
    wait-panel: "#06262b"
    off: "#6f9da0"
typography:
  heading:
    fontFamily: IBM Plex Mono
    fontWeight: 600
  body:
    fontFamily: IBM Plex Mono
    fontWeight: 400
  label:
    fontFamily: IBM Plex Mono
    fontWeight: 400
  button:
    fontFamily: IBM Plex Mono
    fontSize: 0.85rem
    fontWeight: 600
  name:
    fontFamily: JetBrains Mono
    fontSize: 1.6rem
    fontWeight: 800
    lineHeight: 1
    letterSpacing: "-0.05em"
rounded:
  panel: 8px
  control: 6px
  mark: 6px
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

# Panes

Read [DESIGN.md](DESIGN.md) first. It has what all five themes share, such as the logo, the contrast limits and how the page dims. This document has what makes Panes different.

## Overview

Panes looks and works like a dashboard in a terminal. Every part is a frame with its title in the border, and a bar at the bottom lists the keys. It is for people who would rather type than point. It should feel quick, dense and exact.

## Colors

- **Yellow** marks what is active: `#ffd633` on light and `#ffe14d` on dark, with dark ink `#06262b`.
- **Deep teal** is the page on dark, `#06262b`, and a pale teal is the page on light, `#eef6f4`. Panels have the color of the page, because the frames separate them.
- **Links and keys** on light use a dark amber, `#875a00`, because yellow is too pale to read.
- **`shade`** is a gold. On a dimmed page yellow goes toward it, not toward orange or brown.

The colors above come from [`theme.css`](../../src/desktop/ui/theme.css). Change them there, then run `npm run themes:docs`.

## Typography

Everything uses IBM Plex Mono, in weights 400 and 600. Headings, buttons and labels are in lowercase. Only the name in the logo keeps JetBrains Mono, as in every theme.

## Elevation & Depth

Nothing is raised. There are no shadows, no glow and no fills behind panels. A frame shows where a part starts and ends.

## Shapes

Frames have corners of 8 px, buttons and fields 6 px, and the mark 6 px. Lines are 1.5 px, a little stronger than in the other themes, because they carry the layout.

## Components

- **Frames:** the title sits in the top border, except in the sign-in card of My registry, which is the same card as in the other themes. The frame of the current group has the color of the links.
- **The selected section** is a solid yellow bar with dark ink. So is the row that has the focus.
- **The command:** each page shows the `bocker` command that does the same thing.
- **The bar of keys** lists only the keys that work now. Shortcuts stay off while a dialog is open or the user types, and on a small screen the bar is hidden.

## Do's and Don'ts

- **Do** show the key beside each action.
- **Do** keep every shortcut out of text boxes and dialogs.
- **Don't** use yellow for decoration. It means "this is active".
- **Don't** add shortcuts to the other themes. Only Panes has them.
