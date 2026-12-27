# /update-commit-authors — Examples

> **Writing rule for this file.** Write it in ASD-STE100 Simplified Technical English, at about 80% conformance. Use short sentences, the active voice and the imperative for instructions. Put each example in one `## Example: NN — Title` block, with four sections: **Premise**, **Usage**, **Caveats**, **Expected Output**.

---

## Example: 01 — Fix the commits from a Claude branch

### Premise

- The PR branch `devin/1797473877-import-bocker` was at `3ffb3bc`.
- You fast-forwarded it to `claude/pensive-newton-kq3ehs`. It now has 16 new commits by `Claude <noreply@anthropic.com>`.
- The hashes and subjects below are from after the branch moved to Conventional Commits.

### Usage

```
/update-commit-authors 3ffb3bc
```

### Caveats

- The first run is a dry run. Run it again with `--apply` to rewrite.
- The new commits get new hashes and lose their signatures.
- Do not push until the user permits it.

### Expected Output

```
would rewrite 16 of 16 commits on devin/1797473877-import-bocker:
  29ea4d8 docs(maintainers): list every BOCKER_* environment variable in the maintainer guide
  ...
run again with --apply to rewrite them
```

With `--apply`:

```
rewrote 16 of 16 commits on devin/1797473877-import-bocker: 211af02 -> 787156f
  29ea4d8 -> e17c415 docs(maintainers): list every BOCKER_* environment variable in the maintainer guide
  ...
backup: refs/update-commit-authors/backup/devin/1797473877-import-bocker
undo: git update-ref refs/heads/devin/1797473877-import-bocker 211af02...
```

---

## Example: 02 — Credit Devin AI instead of Claude

### Premise

- Devin wrote the last three commits on the current branch.

### Usage

```
/update-commit-authors HEAD~3 --agent devin --apply
```

### Caveats

- The co-authors are Sugato Ray and `Devin AI <158243242+devin-ai-integration[bot]@users.noreply.github.com>`.

### Expected Output

```
rewrote 3 of 3 commits on <branch>: <old> -> <new>
```

---

## Example: 03 — Commits are already on the remote

### Premise

- The commits to rewrite are already on the branch's upstream.

### Usage

```
/update-commit-authors origin/master --apply
```

### Caveats

- The skill stops. Add `--allow-pushed` only when the user permits a force-push.

### Expected Output

```
update-commit-authors: 2 of the commits to rewrite are already on origin/<branch>; rewriting them needs a force-push. Pass --allow-pushed to do it anyway
```
