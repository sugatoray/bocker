---
name: update-commit-authors
description: "Rewrites the authorship of a range of local commits to this repository's convention: Sugato Ray as author and committer, and a message that ends with Co-authored-by trailers for Sugato Ray and the agent (Claude by default, or Codex or Devin AI). Drops the old Co-authored-by and Claude-Session trailers, keeps every tree, date, subject and merge, and leaves commits that are already right untouched. Use this whenever the user runs /update-commit-authors, or asks to fix, normalize or update commit authors, co-authors or attribution on commits brought in from an agent branch. Dry run by default; --apply rewrites the branch and keeps a backup ref. Refuses to rewrite commits already on the branch's upstream unless --allow-pushed is given. Never pushes."
license: Apache-2.0
compatibility: "git 2.x; Python 3.9+ (stdlib only, no dependencies); macOS, Linux and Windows"
disable-model-invocation: true
metadata:
  name: update-commit-authors
  type: skill
  author: sugatoray
  version: "1.0.0"
  source_url: "https://github.com/sugatoray/bocker/tree/master/skills/maint/update-commit-authors"
---

# Updating commit authorship

Commits written by an agent (for example on a `claude/*` branch) carry the agent as author and committer, and trailers such as `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: <url>`. This repository records them instead as:

```
Author:    Sugato Ray <sugatoray@users.noreply.github.com>
Committer: Sugato Ray <sugatoray@users.noreply.github.com>

<subject and body unchanged>

Co-authored-by: Sugato Ray <sugatoray@users.noreply.github.com>
Co-authored-by: Claude <noreply@anthropic.com>
```

The skill rewrites a range of local commits to that form. It runs in the current repository, not in this skill's folder.

## Options

Read these from the invocation text, in any order:

- **`BASE`** (required): the last commit to keep as it is. The skill rewrites `BASE..BRANCH`. When the user names an agent branch that was fast-forwarded onto the PR branch, `BASE` is the PR branch's old head, often its upstream (`@{upstream}`).
- **`--branch NAME`**: the branch to rewrite. Default: the current branch. The branch does not need to be checked out.
- **`--agent claude|codex|devin`**: the second co-author. Default: `claude`. `codex` is `Codex <noreply@openai.com>`; `devin` is `Devin AI <158243242+devin-ai-integration[bot]@users.noreply.github.com>`.
- **`--author "Name <email>"`**: author, committer and first co-author. Default: Sugato Ray.
- **`--co-author "Name <email>"`**: repeatable. Replaces the whole co-author list.
- **`--drop-trailer KEY`**: repeatable. Also removes trailers with this key (`Co-authored-by` and `Claude-Session` always go).
- **`--apply`**: rewrite the branch. Without it the skill only lists the commits it would rewrite.
- **`--allow-pushed`**: also rewrite commits that are already on the branch's upstream. Only with the user's explicit permission, because publishing the result needs a force-push.

## Steps

1. Check that the working tree is clean enough to reason about (`git status -sb`), and find `BASE`. If you fast-forwarded an agent branch, `BASE` is the commit the branch was at before the fast-forward.
2. Dry run, and show the user the list:

   ```
   python3 <skill-dir>/scripts/update_commit_authors.py BASE [--branch NAME] [--agent NAME]
   ```

3. Rewrite with the same arguments plus `--apply`. The script prints each old and new hash, a backup ref (`refs/update-commit-authors/backup/<branch>`) and an undo command.
4. Verify: trees, dates and subjects match the backup (`git log --format='%T %ad %cd %s' BASE..<backup>` against the branch), and every commit has the two trailers (`git log --format='%an|%cn|%(trailers:key=Co-authored-by,valueonly,separator=%x2C)' BASE..BRANCH`).
5. Do not push. Tell the user the branch is ahead of its remote and wait for their permission.

Running it again is safe: commits that are already right keep their hash, and the script prints `nothing to rewrite`.

## Caveats

- Rewritten commits get new hashes, and their signatures are dropped (git cannot keep a signature on a changed commit). Commits that need no change keep theirs. When `commit.gpgSign` is set, git signs the new commits with the user's own key.
- Every commit keeps its original author and committer timestamps, timezones included: the script passes them to `git commit-tree` unchanged, and the committer date is not reset to the time of the run.
- Only the trailers listed above are removed; `Signed-off-by` and other trailers stay, and the co-authors join their block.

See [assets/EXAMPLES.md](assets/EXAMPLES.md) for worked examples.
