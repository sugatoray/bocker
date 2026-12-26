#!/usr/bin/env python3
"""Rewrite the authorship of the commits BASE..BRANCH.

Each commit gets AUTHOR as author and committer, and its message ends with
one Co-authored-by trailer per co-author (AUTHOR, then the agent). Existing
Co-authored-by and session trailers are dropped. Trees, parents' shape,
dates and the rest of each message stay as they are, and commits that are
already right keep their hash (and signature).

Without --apply it only reports what it would rewrite.
"""
import argparse
import re
import subprocess
import sys

SUGATO = 'Sugato Ray <sugatoray@users.noreply.github.com>'
AGENTS = {
    'claude': 'Claude <noreply@anthropic.com>',
    'codex': 'Codex <noreply@openai.com>',
    'devin': 'Devin AI <158243242+devin-ai-integration[bot]@users.noreply.github.com>',
}
DROP = ['Co-authored-by', 'Claude-Session']
BACKUP = 'refs/update-commit-authors/backup/'
PERSON = re.compile(r'^(.+?) <([^<>]*)>$')
IDENT = re.compile(r'^(.+?) <([^<>]*)> (\d+ [+-]\d{4})$')
TRAILER = re.compile(r'^[A-Za-z0-9-]+: ')
KEY = re.compile(r'^([A-Za-z0-9-]+):')


class Failure(Exception):
    pass


def git(*args, data=None, env=None, check=True):
    out = subprocess.run(['git', *args], input=data, capture_output=True, env=env)
    if check and out.returncode:
        raise Failure(out.stderr.decode(errors='replace').strip() or f'git {args[0]} failed')
    return out


def text(*args, check=True):
    out = git(*args, check=check)
    return out.stdout.decode().strip() if out.returncode == 0 else None


def person(value):
    match = PERSON.match(value.strip())
    if not match:
        raise argparse.ArgumentTypeError(f'expected "Name <email>", got {value!r}')
    return match.group(1), match.group(2)


def read_commit(sha):
    raw = git('cat-file', 'commit', sha).stdout
    head, _, message = raw.partition(b'\n\n')
    fields = {'parent': []}
    for line in head.decode(errors='surrogateescape').split('\n'):
        if line.startswith(' '):
            continue  # continuation of a multi-line header such as gpgsig
        key, _, value = line.partition(' ')
        if key == 'parent':
            fields['parent'].append(value)
        elif key in ('tree', 'author', 'committer'):
            fields[key] = value
    for key in ('author', 'committer'):
        match = IDENT.match(fields[key])
        if not match:
            raise Failure(f'{sha}: cannot read the {key} line {fields[key]!r}')
        fields[key] = match.groups()
    fields['message'] = message.decode(errors='surrogateescape')
    return fields


def normalize(message, coauthors, drop=DROP):
    keys = {key.lower() for key in drop}
    lines = [line for line in message.split('\n')
             if not ((match := KEY.match(line)) and match.group(1).lower() in keys)]
    while lines and not lines[-1].strip():
        lines.pop()
    trailers = [f'Co-authored-by: {name} <{email}>' for name, email in coauthors]
    start = len(lines)
    while start and lines[start - 1].strip():
        start -= 1
    if start and all(TRAILER.match(line) for line in lines[start:]):
        return '\n'.join(lines + trailers) + '\n'
    return '\n'.join(lines + [''] + trailers) + '\n'


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    parser.add_argument('base', metavar='BASE', help='rewrite the commits after this one')
    parser.add_argument('--branch', help='branch to rewrite (default: the current branch)')
    parser.add_argument('--author', type=person, default=person(SUGATO),
                        help=f'author and committer (default: {SUGATO})')
    parser.add_argument('--agent', choices=sorted(AGENTS), default='claude',
                        help='second co-author after the author (default: claude)')
    parser.add_argument('--co-author', type=person, action='append', dest='coauthors',
                        help='co-author, repeatable; replaces the author + agent default')
    parser.add_argument('--drop-trailer', action='append', default=[], metavar='KEY',
                        help=f'also remove trailers with this key (always: {", ".join(DROP)})')
    parser.add_argument('--apply', action='store_true', help='rewrite the branch (default: dry run)')
    parser.add_argument('--allow-pushed', action='store_true',
                        help="rewrite commits that are already on the branch's upstream")
    args = parser.parse_args(argv)
    try:
        return run(args)
    except Failure as error:
        print(f'update-commit-authors: {error}', file=sys.stderr)
        return 1


def run(args):
    branch = args.branch or text('symbolic-ref', '--quiet', '--short', 'HEAD', check=False)
    if not branch:
        raise Failure('HEAD is detached; pass --branch NAME')
    ref = f'refs/heads/{branch}'
    old = text('rev-parse', '--verify', '--quiet', ref, check=False)
    if not old:
        raise Failure(f'no branch named {branch}')
    base = text('rev-parse', '--verify', '--quiet', f'{args.base}^{{commit}}', check=False)
    if not base:
        raise Failure(f'{args.base} is not a commit')
    if git('merge-base', '--is-ancestor', base, old, check=False).returncode:
        raise Failure(f'{args.base} is not an ancestor of {branch}')

    name, email = args.author
    coauthors = args.coauthors or [args.author, person(AGENTS[args.agent])]
    drop = DROP + args.drop_trailer
    listing = text('rev-list', '--reverse', '--topo-order', f'{base}..{old}')
    commits = listing.split() if listing else []

    mapping, changed = {}, []
    for sha in commits:
        commit = read_commit(sha)
        parents = [mapping.get(parent, parent) for parent in commit['parent']]
        message = normalize(commit['message'], coauthors, drop)
        right = (commit['author'][:2] == (name, email) and commit['committer'][:2] == (name, email)
                 and message == commit['message'] and parents == commit['parent'])
        if right:
            mapping[sha] = sha
            continue
        changed.append((sha, commit, parents, message))
        mapping[sha] = None  # filled in by --apply

    if not changed:
        print(f'nothing to rewrite on {branch} ({len(commits)} commits checked)')
        return 0

    upstream = text('rev-parse', '--abbrev-ref', '--symbolic-full-name', f'{branch}@{{upstream}}', check=False)
    if upstream and not args.allow_pushed:
        pushed = [sha for sha, *_ in changed
                  if git('merge-base', '--is-ancestor', sha, upstream, check=False).returncode == 0]
        if pushed:
            raise Failure(f'{len(pushed)} of the commits to rewrite are already on {upstream}; '
                          'rewriting them needs a force-push. Pass --allow-pushed to do it anyway')

    verb = 'rewrote' if args.apply else 'would rewrite'
    if not args.apply:
        print(f'{verb} {len(changed)} of {len(commits)} commits on {branch}:')
        for sha, commit, _, _ in changed:
            print(f'  {sha[:7]} {commit["message"].split(chr(10), 1)[0]}')
        print('run again with --apply to rewrite them')
        return 0

    for sha, commit, _, message in changed:
        parents = [mapping.get(parent, parent) for parent in commit['parent']]
        env = dict(__import__('os').environ,
                   GIT_AUTHOR_NAME=name, GIT_AUTHOR_EMAIL=email, GIT_AUTHOR_DATE=commit['author'][2],
                   GIT_COMMITTER_NAME=name, GIT_COMMITTER_EMAIL=email,
                   GIT_COMMITTER_DATE=commit['committer'][2])
        command = ['commit-tree', commit['tree']]
        for parent in parents:
            command += ['-p', parent]
        new = git(*command, data=message.encode(errors='surrogateescape'), env=env).stdout.decode().strip()
        mapping[sha] = new
    new = mapping[commits[-1]]
    git('update-ref', f'{BACKUP}{branch}', old)
    git('update-ref', '-m', 'update-commit-authors', ref, new, old)
    print(f'{verb} {len(changed)} of {len(commits)} commits on {branch}: {old[:7]} -> {new[:7]}')
    for sha, commit, _, _ in changed:
        print(f'  {sha[:7]} -> {mapping[sha][:7]} {commit["message"].split(chr(10), 1)[0]}')
    print(f'backup: {BACKUP}{branch}')
    print(f'undo: git update-ref {ref} {old}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
