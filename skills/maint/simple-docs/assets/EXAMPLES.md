# /simple-docs — Examples

> **Writing rule for this file.** Write it in ASD-STE100 Simplified Technical English, at about 80% conformance. Use short sentences, the active voice and the imperative for instructions. Put each example in one `## Example: NN — Title` block, with four sections: **Premise**, **Usage**, **Caveats**, **Expected Output**.

---

## Example: 01 — Rewrite a guide

### Premise

- `meta/MAINTAINERS.md` has long paragraphs. Only 74% of its sentences are short.

### Usage

```
/simple-docs meta/MAINTAINERS.md
```

### Caveats

- The new file has more lines than the old one.
- Read the lost facts one by one. In this example the folder moved to one sentence above a table, so the full path is lost on purpose.

### Expected Output

```
meta/MAINTAINERS.md: 100% (743 of 743 sentences are short)
lost code: tests/packages/bocker/attach.sh
...
```

A long paragraph such as this:

```markdown
Run `npm ci` at the repository root after cloning or when the lockfile changes. After editing the YAML, run `npm run keywords:sync` and `npm run keywords:check`. Commit the YAML and updated manifests together.
```

becomes a list of steps:

```markdown
1. Run `npm ci` at the repository root. This is necessary after you clone, or when the lockfile changes.
2. Edit the YAML file.
3. Run `npm run keywords:sync` and `npm run keywords:check`.
4. Commit the YAML file and the updated manifests together.
```

---

## Example: 02 — See the problems only

### Premise

- You want to know which parts of a guide are hard to read.

### Usage

```
/simple-docs --check meta/PUBLISH.md
```

### Caveats

- The skill changes no files.
- `CODE` in the output is a piece of inline code. It counts as one word.

### Expected Output

```
meta/PUBLISH.md:117: sentence has 29 words: The launcher names the platform packages as exact-version CO…
...
meta/PUBLISH.md: 95% (134 of 141 sentences are short)
```

---

## Example: 03 — Compare with an older revision

### Premise

- You already committed the rewrite. You want to compare it with the text on `master`.

### Usage

```
/simple-docs --check --against master meta/PUBLISH.md
```

### Caveats

- The script compares names, links, numbers and headings. Read the text yourself to find a changed meaning.

### Expected Output

```
meta/PUBLISH.md: 100% (210 of 210 sentences are short)
no facts lost since master
```
