# Scrolls — Project Memory

Before doing ANY work in this project, read `docs/.scrolls/STARTER.md` first — it tells you which of the other `docs/.scrolls/*.md` files to read, in what order, and when to update each of them.

Always keep [`meta/MAINTAINERS.md`](meta/MAINTAINERS.md) current. Review it at the end of each session and update it when the layout, test workflow, release procedure, or maintenance conventions change.

**Quick summary for the `docs/.scrolls/` directory**:

Start with **`docs/.scrolls/STARTER.md`** — it explains the reading order for the rest of `docs/.scrolls/` (`SPEC.md` for the full feature list, `HANDOFF.md` for the latest session's state, `GAP_ANALYSIS.md`/`GAP_CONTEXT.md` for known gaps and why, `PLAN.md` for the prioritized backlog, `WISDOM.md` for hard-won lessons and traps to avoid). These files are the project's working memory across sessions and are kept up to date as the app evolves.

## Subagents keep their own notes

When several subagents work at the same time, each one keeps a temporary memory of its own, so that it can recover after an auto-compaction. The scrolls stay the shared memory.

- **Where:** `.trash/subagents/s-<subagent-id>/notes.md` in the **main checkout**, also when the subagent works in a git worktree. Git ignores `.trash/`, so notes are never committed.
- **What:** goal, progress, priorities, gotchas, left-over work and blockers. Name the branch, the worktree and the last commit.
- **When:** create the file before the first change, and update it at each milestone. After a compaction, read it before anything else.
- **Who:** a subagent writes only to its own file, and doesn't edit `docs/.scrolls/`, because parallel edits conflict. The main agent puts this rule, with the full path, in each subagent's prompt.
- **After the work is merged into the current branch:** update the scrolls with `/scrolls-update`, and move what is worth keeping from the notes (gotchas to `WISDOM.md`, left-over work to `PLAN.md` and `GAP_ANALYSIS.md`).
