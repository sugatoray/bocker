---
name: simple-docs
description: "Rewrites Markdown documentation in simple language: ASD-STE100 Simplified Technical English at about 80%, with bullets, numbered steps, indented sub-points and tables in place of long paragraphs. Keeps every fact, command, path, number, link and heading anchor, and checks this with a script that compares the new text with the old. Use this whenever the user runs /simple-docs, or asks to simplify, restructure or shorten the wording of a guide such as meta/MAINTAINERS.md or meta/PUBLISH.md, or to write a new one in this style. With --check it only reports long sentences and paragraphs. Never commits or pushes unless the user asks."
license: Apache-2.0
compatibility: "Python 3.9+ (stdlib only, no dependencies); git 2.x to compare with the old text; macOS, Linux and Windows"
disable-model-invocation: true
metadata:
  name: simple-docs
  type: skill
  author: sugatoray
  version: "1.0.0"
  source_url: "https://github.com/sugatoray/bocker/tree/master/skills/maint/simple-docs"
---

# Writing simple documentation

This skill makes a guide easy to read. It changes the words and the structure. It does not change the facts.

"About 80%" means: follow the rules below, but break one when a sentence is clearer without it. This is not certified ASD-STE100. The full standard also has a fixed dictionary, which this skill does not apply.

## Options

Read these from the invocation text, in any order:

- **`FILE...`**: the Markdown files to rewrite, or a new file to write. If the user names none, use the files that they are talking about. If that is not clear, ask.
- **`--check`**: report the problems and stop. Change nothing.
- **`--against REV`**: the git revision to compare with. Default: `HEAD`.

## Rules

### Words

- Use short, common words. Use one word for one meaning in the whole file.
- Keep technical names as they are: commands, paths, options, product names.
- Keep the spelling of the project (for example "licence").
- Explain an abbreviation at its first use, unless each reader of the file knows it.
- Keep "a", "an" and "the". Do not write in telegram style.

### Sentences

- Write 20 words at most in an instruction, and 25 at most in a description.
- Put one instruction in one sentence.
- Use the imperative for instructions: "Run the tests."
- Use the active voice and simple tenses.
- Put a condition first: "If the build fails, read the log."
- Put a warning before the step that it applies to.

### Structure

| The content is | Use |
| --- | --- |
| Steps in an order | A numbered list |
| Facts or rules without an order | Bullets |
| Details of one step or fact | Indented bullets below it, two levels at most |
| The same two or more properties of many things | A table |
| Commands to copy | A code block |
| One idea in one or two sentences | A short paragraph |

- Start a section with one sentence that says what it is for.
- Give each topic its own heading. Split a section when it covers more than one topic.
- Start a long bullet with a bold label, so that a reader can scan the list.
- Write six sentences at most in a paragraph, and four at most in a bullet.

### Facts

- Keep each command, path, number, link, condition, exception and reason.
- Keep words such as "not", "only", "never", "unless" and "until" with the correct fact.
- Keep each heading that a link points to. If you must rename one, change its links also.
- If a fact looks wrong or old, do not repair it silently. Check it, then tell the user.

## Steps

1. Run the check, to see what needs work:

   ```
   python3 <skill-dir>/scripts/check_docs.py FILE...
   ```

   With `--check`, report the result and stop.
2. Look for things that depend on the file: links to its headings, and scripts or tests that read it. `git grep FILENAME` finds them. Keep the format that they need.
3. Read the whole file. Then rewrite it by the rules above. Do not edit generated files, changelog entries of released versions, licences or quoted text.
4. Compare the new text with the old text:

   ```
   python3 <skill-dir>/scripts/check_docs.py FILE... --against HEAD
   ```

   - If you moved text between files, give all of these files in one command.
   - Put back each fact that the script reports as lost. If you removed one on purpose, tell the user which one and why.
5. Read the old and new text side by side, one section at a time. The script finds lost names and numbers. It does not find a changed meaning.
6. Run the tests that read the file, and `git diff --check`.
7. Tell the user what changed, the score before and after, and each fact that you removed or could not confirm. Commit or push only when the user asks.

## Caveats

- The script measures length and lost facts only. A file with 100% can still be unclear or wrong.
- The rewritten file often has more lines. The aim is less effort to read, not fewer lines.
- A reference table with long cells is not checked. Simplify it by hand if the user asks.

See [assets/EXAMPLES.md](assets/EXAMPLES.md) for worked examples.
