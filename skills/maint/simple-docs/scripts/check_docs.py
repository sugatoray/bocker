#!/usr/bin/env python3
"""Check that Markdown files are easy to read, and that a rewrite kept every fact.

Usage: check_docs.py FILE... [--against REV] [--min PERCENT]

Reports sentences over 25 words, paragraphs over 6 sentences and list items over
4 sentences. With --against, also lists the code, links, numbers and headings
that were in the files at the git revision REV and are in none of them now.

Exit status: 0 when the files pass, 1 when they don't, 2 when an input can't be read.
It measures length and lost facts only. It can't tell whether the text is true.
"""
import argparse
import pathlib
import re
import subprocess
import sys

MAX_WORDS = 25
MAX_SENTENCES = {'paragraph': 6, 'list item': 4}
FENCE = re.compile(r'^\s*(```|~~~)')
ITEM = re.compile(r'^\s*(?:[-*+]|\d+[.)])\s+')
HEADING = re.compile(r'^#{1,6}\s+(.*?)\s*#*$')
CODE = re.compile(r'(`+)(.+?)\1', re.S)
LINK = re.compile(r'\]\(([^)\s]+)[^)]*\)')
IMAGE_OR_LINK = re.compile(r'!?\[([^\[\]]*)\]\([^)]*\)')
NUMBER = re.compile(r'(?<![\w.])\d+(?:[.,:]\d+)*')
ABBREVIATION = re.compile(r'\b(e\.g|i\.e|etc|vs)\.', re.I)


def split(text):
    """Return (blocks, fenced lines); a block is [kind, line number, text]."""
    blocks, fenced, fence, current = [], [], None, None
    for number, line in enumerate(text.splitlines(), 1):
        marker = FENCE.match(line)
        if fence or marker:
            if marker and fence in (None, marker.group(1)):
                fence = None if fence else marker.group(1)
            else:
                fenced.append(line.strip())
            current = None
            continue
        stripped = line.strip().lstrip('>').strip()
        if not stripped:
            current = None
        elif HEADING.match(stripped):
            blocks.append(['heading', number, HEADING.match(stripped).group(1)])
            current = None
        elif stripped.startswith('|'):
            blocks.append(['table', number, stripped])
            current = None
        elif ITEM.match(line):
            current = ['list item', number, ITEM.sub('', line)]
            blocks.append(current)
        elif current:
            current[2] += ' ' + stripped
        else:
            current = ['paragraph', number, stripped]
            blocks.append(current)
    return blocks, fenced


def sentences(text):
    text = CODE.sub('CODE', text)
    text = IMAGE_OR_LINK.sub(r'\1', IMAGE_OR_LINK.sub(r'\1', text))
    text = ABBREVIATION.sub(lambda match: match.group(1).replace('.', ''), text)
    parts = re.split(r'(?<=[.!?])[*_)"”]*\s+(?=[*_("“]*[A-Z0-9])', text)
    return [part for part in parts if re.search(r'\w', part)]


def slug(heading):
    text = IMAGE_OR_LINK.sub(r'\1', heading).replace('`', '').lower()
    return re.sub(r'[^\w\- ]', '', text).replace(' ', '-')


def facts(text):
    found = set()
    blocks, fenced = split(text)
    found.update(('code', line) for line in fenced if line)
    for kind, _, body in blocks:
        if kind == 'heading':
            found.add(('heading', slug(body)))
        found.update(('code', ' '.join(match.group(2).split())) for match in CODE.finditer(body))
        plain = CODE.sub(' ', body)
        found.update(('link', target) for target in LINK.findall(plain))
        found.update(('number', number) for number in NUMBER.findall(LINK.sub(']', plain)))
    return found


def read_old(path, revision):
    known = subprocess.run(['git', 'rev-parse', '--verify', '-q', revision + '^{commit}'],
                           cwd=path.parent, capture_output=True, text=True)
    if known.returncode:
        raise SystemExit(f'check_docs: unknown revision {revision}')
    shown = subprocess.run(['git', 'show', f'{revision}:./{path.name}'],
                           cwd=path.parent, capture_output=True, text=True, encoding='utf-8')
    return '' if shown.returncode else shown.stdout  # a file that is new since REV


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('files', nargs='+', type=pathlib.Path, metavar='FILE')
    parser.add_argument('--against', metavar='REV', help='list facts lost since this git revision')
    parser.add_argument('--min', type=int, default=80, metavar='PERCENT',
                        help='lowest share of short sentences that passes (default 80)')
    options = parser.parse_args()
    passed, old, new, new_text = True, set(), set(), ''
    for path in options.files:
        try:
            text = path.read_text(encoding='utf-8')
            if options.against:
                old |= facts(read_old(path, options.against))
        except (OSError, SystemExit) as error:
            print(error, file=sys.stderr)
            return 2
        new |= facts(text)
        new_text += ' '.join(text.split()) + '\n'
        total = short = 0
        for kind, line, body in split(text)[0]:
            if kind not in MAX_SENTENCES:
                continue
            parts = sentences(body)
            for part in parts:
                words = len(re.findall(r"[\w'’./-]*\w[\w'’./-]*", part))
                total += 1
                short += words <= MAX_WORDS
                if words > MAX_WORDS:
                    print(f'{path}:{line}: sentence has {words} words: {part[:60]}…')
            if len(parts) > MAX_SENTENCES[kind]:
                print(f'{path}:{line}: {kind} has {len(parts)} sentences')
                passed = False
        score = 100 * short // total if total else 100
        passed = passed and score >= options.min
        print(f'{path}: {score}% ({short} of {total} sentences are short)')
    if options.against:
        lost = sorted(fact for fact in old - new if not (fact[0] == 'code' and fact[1] in new_text))
        for kind, value in lost:
            print(f'lost {kind}: {value}')
        if not lost:
            print(f'no facts lost since {options.against}')
        passed = passed and not lost
    return 0 if passed else 1


if __name__ == '__main__':
    sys.exit(main())
