#!/usr/bin/env python3
"""Create or update the GitHub milestone Release-v<VERSION>.

The milestone gets exactly this template and nothing else:

    Title:       Release-v<VERSION>
    Description: Release milestone for v<VERSION>
    Due date:    none, unless --due is given

The script talks to GitHub only through `gh api`, with the request body
passed on stdin (`--input -`), so no tool can add text to the description.
After each write it reads the milestone back. If the description is not the
template line exactly (for example, a footer was appended), it writes the
template line again once; if GitHub still holds other text, it stops with an
error and prints what GitHub holds.

With --dry-run it only reports what it would send.
"""
import argparse
import datetime
import json
import re
import subprocess
import sys

VERSION = re.compile(r'^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$')
REMOTE = re.compile(r'github\.com[:/]([^/\s]+)/([^/\s]+?)(?:\.git)?/?$')


class Failure(Exception):
    pass


def template(version):
    return f'Release-v{version}', f'Release milestone for v{version}'


def parse_version(text):
    version = text.strip()
    for prefix in ('Release-v', 'release-v', 'v', 'V'):
        if version.startswith(prefix):
            version = version[len(prefix):]
            break
    if not VERSION.match(version):
        raise Failure(f'not a version: {text!r} (expected MAJOR.MINOR.PATCH, such as 0.41.1)')
    return version


def parse_due(text):
    try:
        day = datetime.date.fromisoformat(text.strip())
    except ValueError:
        raise Failure(f'not a date: {text!r} (expected YYYY-MM-DD, such as 2027-02-15)') from None
    return f'{day.isoformat()}T00:00:00Z'


def gh(*args, body=None):
    cmd = ['gh', 'api', *args]
    data = None
    if body is not None:
        cmd += ['--input', '-']
        data = json.dumps(body)
    try:
        out = subprocess.run(cmd, input=data, capture_output=True, text=True)
    except FileNotFoundError:
        raise Failure('gh is not installed; see https://cli.github.com') from None
    if out.returncode:
        raise Failure(out.stderr.strip() or out.stdout.strip() or f'gh api {args[-1]} failed')
    return json.loads(out.stdout) if out.stdout.strip() else None


def find_repo(repo):
    if repo:
        if not re.match(r'^[^/\s]+/[^/\s]+$', repo):
            raise Failure(f'not OWNER/NAME: {repo!r}')
        return repo
    out = subprocess.run(['git', 'remote', 'get-url', 'origin'], capture_output=True, text=True)
    match = REMOTE.search(out.stdout.strip()) if out.returncode == 0 else None
    if not match:
        raise Failure('cannot find the GitHub repository from the origin remote; pass --repo OWNER/NAME')
    return f'{match.group(1)}/{match.group(2)}'


def find_milestone(repo, title):
    page = 1
    while True:
        items = gh(f'repos/{repo}/milestones?state=all&per_page=100&page={page}') or []
        for item in items:
            if item.get('title') == title:
                return item
        if len(items) < 100:
            return None
        page += 1


def wanted_fields(milestone, title, description, due, clear_due):
    fields = {'title': title, 'description': description}
    if due is not None:
        fields['due_on'] = due
    elif clear_due or milestone is None:
        fields['due_on'] = None
    return fields


def differences(milestone, fields):
    if milestone is None:
        return dict(fields)
    changed = {}
    for key, value in fields.items():
        have = milestone.get(key)
        if key == 'due_on':
            if (have or '')[:10] != (value or '')[:10]:
                changed[key] = value
        elif have != value:
            changed[key] = value
    return changed


def main(argv=None):
    parser = argparse.ArgumentParser(description='Create or update the milestone Release-v<VERSION>.')
    parser.add_argument('version', help='the release version, such as 0.41.1 (a leading v is dropped)')
    parser.add_argument('--due', metavar='YYYY-MM-DD', help='the due date; without it no due date is set')
    parser.add_argument('--clear-due', action='store_true', help='remove the due date of an existing milestone')
    parser.add_argument('--repo', metavar='OWNER/NAME', help='default: the origin remote of the current repository')
    parser.add_argument('--dry-run', action='store_true', help='report what would be sent and stop')
    args = parser.parse_args(argv)

    try:
        if args.due and args.clear_due:
            raise Failure('give --due or --clear-due, not both')
        version = parse_version(args.version)
        due = parse_due(args.due) if args.due else None
        title, description = template(version)
        repo = find_repo(args.repo)

        milestone = find_milestone(repo, title)
        fields = wanted_fields(milestone, title, description, due, args.clear_due)
        changed = differences(milestone, fields)
        body = {k: v for k, v in changed.items() if not (milestone is None and k == 'due_on' and v is None)}

        if not changed:
            print(f'milestone #{milestone["number"]} {title} is already correct; nothing sent')
            print(milestone.get('html_url', ''))
            return 0

        if milestone is None:
            action, method, path = 'create', 'POST', f'repos/{repo}/milestones'
        else:
            action, method, path = 'update', 'PATCH', f'repos/{repo}/milestones/{milestone["number"]}'

        if args.dry_run:
            print(f'would {action} {title} in {repo} with:')
            print(json.dumps(body, indent=2))
            return 0

        result = gh('-X', method, path, body=body)
        number = result['number']
        check = gh(f'repos/{repo}/milestones/{number}')
        if check.get('description') != description:
            print(f'GitHub holds another description: {check.get("description")!r}; writing the template again',
                  file=sys.stderr)
            gh('-X', 'PATCH', f'repos/{repo}/milestones/{number}', body={'description': description})
            check = gh(f'repos/{repo}/milestones/{number}')
        problems = []
        if check.get('title') != title:
            problems.append(f'title is {check.get("title")!r}, not {title!r}')
        if check.get('description') != description:
            problems.append(f'description is {check.get("description")!r}, not {description!r}')
        if 'due_on' in fields and (check.get('due_on') or '')[:10] != (fields['due_on'] or '')[:10]:
            problems.append(f'due date is {check.get("due_on")!r}, not {fields["due_on"]!r}')
        if problems:
            raise Failure(f'milestone #{number} does not match the template: ' + '; '.join(problems))

        verb = 'created' if action == 'create' else 'updated'
        due_text = (check.get('due_on') or '')[:10] or 'none'
        print(f'{verb} milestone #{number} {title}')
        print(f'  description: {check["description"]}')
        print(f'  due date: {due_text}')
        print(check.get('html_url', ''))
        return 0
    except Failure as err:
        print(f'gh-create-milestone: {err}', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
