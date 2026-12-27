# /update-banners — Examples

> **Writing rule for this file.** Write it in ASD-STE100 Simplified Technical English, at about 80% conformance. Use short sentences, the active voice and the imperative for instructions. Put each example in one `## Example: NN — Title` block, with four sections: **Premise**, **Usage**, **Caveats**, **Expected Output**.

---

## Example: 01 — Change the launcher's tagline

### Premise

- You want new words on the main Bocker banner.

### Usage

```
/update-banners --package bocker change the tagline to "Linux containers on every desktop."
```

### Caveats

- The skill edits `tagline` in `config.yaml`. The companion packages have their own taglines, so their images do not change.

### Expected Output

```
Wrote src/packages/bocker/docs/banner/bocker-banner.html
Wrote src/packages/bocker/docs/banner/banner_2x.png
```

---

## Example: 02 — Refresh the banners after a version bump

### Premise

- You ran `node scripts/bump-version.cjs NEW_VERSION` in `src/packages/bocker/`.

### Usage

```
/update-banners
```

### Caveats

- Only the launcher's banner shows the version. The other images do not change.

### Expected Output

```
Wrote src/packages/bocker/docs/banner/bocker-banner.html
Wrote src/packages/bocker/docs/banner/banner_2x.png
```

---

## Example: 03 — Change a group of packages

### Premise

- You want a shorter first sentence on the four VM image banners.

### Usage

```
/update-banners on the VM images, say "Start the VM without GitHub." in place of "Start the VM where GitHub is blocked."
```

### Caveats

- The macOS and Windows images are in two groups. The skill changes the two groups.
- Look at all four images before you commit.

### Expected Output

```
Wrote src/packages/bocker/docs/banner/platform-packages/bocker-vm-darwin-arm64.html
Wrote src/packages/bocker/docs/banner/platform-packages/bocker-vm-darwin-x64.html
Wrote src/packages/bocker/docs/banner/platform-packages/bocker-vm-win32-x64.html
Wrote src/packages/bocker/docs/banner/platform-packages/bocker-vm-win32-arm64.html
```

The four `_2x.png` files follow.

---

## Example: 04 — See what is out of date

### Premise

- Someone changed `config.yaml` and did not rebuild.

### Usage

```
/update-banners --check
```

### Caveats

- The skill changes no files.

### Expected Output

```
Out of date: bocker-banner.html, banner_2x.png
Run npm run banner:png at the repository root.
```

---

## Example: 05 — The text does not fit

### Premise

- A new terminal line on the launcher's banner is too long.

### Usage

```
/update-banners --package bocker add two --build-arg options to the build command in the demo
```

### Caveats

- The builder does not write the PNG. The skill makes the line shorter, or asks you, and then builds again.

### Expected Output

```
bocker-banner.html: text is too wide in .term-body
```
