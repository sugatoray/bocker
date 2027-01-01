---
version: alpha
name: "Bocker: Lights Out"
description: "The default. Pure black or plain white, neutral grays and one blue."
colors:
  primary: "#0f6cbd"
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
    hover: "#eaf1f6"
    selected: "#e3f1fd"
    selected-line: "#b9dcf8"
    current: "#e3f1fd"
    current-line: "transparent"
    current-text: "#0b5cab"
    danger: "#b42318"
    danger-line: "#dc9a93"
    danger-hover: "#fff1ef"
    focus: "#0f6cbd"
    accent: "#0f6cbd"
    accent-hover: "#0b5aa0"
    on-accent: "#fff"
    link: "#0f6cbd"
    icon: "#536471"
    bar: "transparent"
    bar-text: "#0f1419"
    bar-muted: "#536471"
    bar-line: "#d5dde2"
    bar-control: "#d5dde2"
    bar-hover: "#eaf1f6"
    bar-on: "#2c7a2c"
    brand: "#6cc4fb"
    brand-end: "#1d9bf0"
    shade: "#083f73"
    brand-shade: "#0f6cbd"
    wordmark: "#0f6cbd"
    glow: "rgb(29 155 240 / .12)"
    console: "#0a0a0b"
    console-text: "#e7e9ea"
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
    selected: "#0c2436"
    selected-line: "#17405f"
    current: "#0c2436"
    current-line: "transparent"
    current-text: "#4db3f7"
    danger: "#ff8a7a"
    danger-line: "#7d4038"
    danger-hover: "#2a1412"
    focus: "#4db3f7"
    accent: "#1d9bf0"
    accent-hover: "#4db3f7"
    on-accent: "#071a1d"
    link: "#4db3f7"
    icon: "#93a6a9"
    bar: "transparent"
    bar-text: "#e7e9ea"
    bar-muted: "#93a6a9"
    bar-line: "#2f3336"
    bar-control: "#2f3336"
    bar-hover: "#16181c"
    bar-on: "#9fd88a"
    brand: "#1d9bf0"
    brand-end: "#e7e9ea"
    shade: "#083f73"
    brand-shade: "#0f6cbd"
    wordmark: "#4db3f7"
    glow: "rgb(29 155 240 / .12)"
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

# Lights Out

Read [DESIGN.md](DESIGN.md) first. It has what all five themes share, such as the logo, the contrast limits and how the page dims. This document has what makes Lights Out different.

## Overview

Lights Out is the default theme. In the dark it is pure black, so that the content floats. In the light it is plain white. One blue leads the eye, and everything else is a neutral gray. It should feel calm, exact and expensive.

## Colors

- **Blue** is the only accent: `#0f6cbd` on light, where it carries white text, and `#1d9bf0` on dark, where it carries dark ink.
- **The mark** goes from `#6cc4fb` to `#1d9bf0` on light, and from the blue to near white on dark.
- **`shade`** is a deep navy. Filled blue parts go toward it when the user dims the light page. The mark goes toward `brand-shade` instead, a lighter blue, so that it stays bright.
- Green, yellow and red are only for the state of containers and for actions that delete.

The colors above come from [`theme.css`](../../src/desktop/ui/theme.css). Change them there, then run `npm run themes:docs`.

## Typography

Headings use Bricolage Grotesque, text uses Public Sans, and small labels, commands and logs use JetBrains Mono.

## Elevation & Depth

There are no shadows. A soft blue glow sits behind the logo, in the top left corner, and fades out before it reaches the content. Panels differ from the page by a small step in lightness and a thin line. High contrast removes the glow.

## Shapes

Panels have corners of 16 px, buttons and fields 11 px, and the mark 9 px. Lines are 1 px.

## Components

The main button is a filled blue, with white text on light and dark ink on dark. On a dimmed page its white text gets softer with the page, but high contrast keeps it white. The selected section has a pale blue fill and blue text.

## Do's and Don'ts

- **Do** use the blue for one main action on a screen.
- **Do** keep the dark page at `#000`, so that the theme keeps its name.
- **Don't** add a second accent color.
- **Don't** use the blue for the state of a container.
