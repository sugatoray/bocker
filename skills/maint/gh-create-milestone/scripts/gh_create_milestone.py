#!/usr/bin/env python3
"""Create or update the GitHub milestones Release-v<VERSION>.

Each milestone gets exactly this template and nothing else:

    Title:       Release-v<VERSION>
    Description: Release milestone for v<VERSION>
    Due date:    none, unless --due is given

VERSIONS is one version (0.42.0), a range (0.42.0..0.45.0) or a list
(0.42.0,0.43.0). --workflow picks how the milestones are written:

    gh      `gh api`, with the request body on stdin (the default)
    api     the GitHub REST API directly, with GH_TOKEN, GITHUB_TOKEN or `gh auth token`
    action  start the gh-create-milestone.yml workflow, which writes them with
            the repository's own token, and wait for it

After the writes, the script reads each milestone back. With gh or api, if a
description is not the template line exactly (for example, a footer was
appended), it writes the template line again once. If GitHub still holds
other text, it stops with an error and prints what GitHub holds.

With --dry-run it only reports what it would send.
"""
import argparse
import datetime
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request

VERSION = re.compile(r'^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$')
PLAIN = re.compile(r'^(\d+)\.(\d+)\.(\d+)$')
REMOTE = re.compile(r'github\.com[:/]([^/\s]+)/([^/\s]+?)(?:\.git)?/?$')
WORKFLOW = 'gh-create-milestone.yml'
MAX_VERSIONS = 50
API_URL = os.environ.get('GH_CREATE_MILESTONE_API_URL', 'https://api.github.com')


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


def expand_range(text):
    first, last = (parse_version(part) for part in text.split('..', 1))
    a, b = PLAIN.match(first), PLAIN.match(last)
    if not (a and b):
        raise Failure(f'a range takes plain versions such as 0.42.0..0.45.0, not {text!r}')
    a, b = [int(n) for n in a.groups()], [int(n) for n in b.groups()]
    moving = next((i for i in range(3) if a[i] != b[i]), None)
    if moving is None:
        return [first]
    if a[moving] > b[moving] or any(a[i] or b[i] for i in range(moving + 1, 3)):
        raise Failure(f'not a range: {text!r}; only one part may change, and the parts after it must be 0 '
                      '(such as 0.42.0..0.45.0 or 0.41.1..0.41.4)')
    versions = []
    for n in range(a[moving], b[moving] + 1):
        parts = list(a)
        parts[moving] = n
        versions.append('.'.join(map(str, parts)))
    return versions


def parse_versions(items):
    versions = []
    for item in items:
        for token in re.split(r'[,\s]+', item.strip()):
            if not token:
                continue
            for version in expand_range(token) if '..' in token else [parse_version(token)]:
                if version not in versions:
                    versions.append(version)
    if not versions:
        raise Failure('give at least one version')
    if len(versions) > MAX_VERSIONS:
        raise Failure(f'{len(versions)} versions is more than {MAX_VERSIONS}; give a smaller range')
    return versions


def parse_due(text):
    try:
        day = datetime.date.fromisoformat(text.strip())
    except ValueError:
        raise Failure(f'not a date: {text!r} (expected YYYY-MM-DD, such as 2027-02-15)') from None
    return f'{day.isoformat()}T00:00:00Z'


class GhClient:
    """Calls `gh api`; a body goes in on stdin as JSON, exactly as built."""

    def request(self, method, path, body=None):
        cmd = ['gh', 'api']
        if method != 'GET':
            cmd += ['-X', method]
        cmd.append(path)
        data = None
        if body is not None:
            cmd += ['--input', '-']
            data = json.dumps(body)
        try:
            out = subprocess.run(cmd, input=data, capture_output=True, text=True)
        except FileNotFoundError:
            raise Failure('gh is not installed; see https://cli.github.com, or use --workflow api') from None
        if out.returncode:
            raise Failure(out.stderr.strip() or out.stdout.strip() or f'gh api {path} failed')
        return json.loads(out.stdout) if out.stdout.strip() else None


class ApiClient:
    """Calls the GitHub REST API directly with a token."""

    def __init__(self):
        self.token = os.environ.get('GH_TOKEN') or os.environ.get('GITHUB_TOKEN') or self.gh_token()
        if not self.token:
            raise Failure('no token: set GH_TOKEN or GITHUB_TOKEN, or sign in with gh auth login')

    @staticmethod
    def gh_token():
        try:
            out = subprocess.run(['gh', 'auth', 'token'], capture_output=True, text=True)
        except FileNotFoundError:
            return ''
        return out.stdout.strip() if out.returncode == 0 else ''

    def request(self, method, path, body=None):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(f'{API_URL}/{path}', data=data, method=method, headers={
            'Accept': 'application/vnd.github+json',
            'Authorization': f'Bearer {self.token}',
            'X-GitHub-Api-Version': '2022-11-28',
            'Content-Type': 'application/json',
            'User-Agent': 'gh-create-milestone',
        })
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                text = resp.read().decode()
        except urllib.error.HTTPError as err:
            raise Failure(f'{method} {path}: HTTP {err.code} {err.read().decode(errors="replace").strip()}') from None
        except urllib.error.URLError as err:
            raise Failure(f'{method} {path}: {err.reason}') from None
        return json.loads(text) if text.strip() else None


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


def list_milestones(client, repo):
    found, page = {}, 1
    while True:
        items = client.request('GET', f'repos/{repo}/milestones?state=all&per_page=100&page={page}') or []
        for item in items:
            found.setdefault(item.get('title'), item)
        if len(items) < 100:
            return found
        page += 1


def plan(milestone, title, description, due, clear_due):
    """The fields to send: only those that differ from what GitHub holds."""
    fields = {'title': title, 'description': description}
    if due is not None:
        fields['due_on'] = due
    elif clear_due:
        fields['due_on'] = None
    if milestone is None:
        return {k: v for k, v in fields.items() if v is not None}
    changed = {}
    for key, value in fields.items():
        have = milestone.get(key)
        if key == 'due_on':
            if (have or '')[:10] != (value or '')[:10]:
                changed[key] = value
        elif have != value:
            changed[key] = value
    return changed


def check(milestone, title, description, due, clear_due):
    problems = []
    if milestone.get('title') != title:
        problems.append(f'title is {milestone.get("title")!r}, not {title!r}')
    if milestone.get('description') != description:
        problems.append(f'description is {milestone.get("description")!r}, not {description!r}')
    if due is not None or clear_due:
        if (milestone.get('due_on') or '')[:10] != (due or '')[:10]:
            problems.append(f'due date is {milestone.get("due_on")!r}, not {due!r}')
    return problems


def show(verb, milestone):
    print(f'{verb} milestone #{milestone["number"]} {milestone["title"]}')
    print(f'  description: {milestone.get("description")}')
    print(f'  due date: {(milestone.get("due_on") or "")[:10] or "none"}')
    print(f'  {milestone.get("html_url", "")}')


def write_directly(client, repo, versions, due, clear_due, dry_run):
    existing = list_milestones(client, repo)
    failures = 0
    for version in versions:
        title, description = template(version)
        milestone = existing.get(title)
        body = plan(milestone, title, description, due, clear_due)
        if not body:
            print(f'milestone #{milestone["number"]} {title} is already correct; nothing sent')
            continue
        if milestone is None:
            action, method, path = 'create', 'POST', f'repos/{repo}/milestones'
        else:
            action, method, path = 'update', 'PATCH', f'repos/{repo}/milestones/{milestone["number"]}'
        if dry_run:
            print(f'would {action} {title} in {repo} with:')
            print(json.dumps(body, indent=2))
            continue
        number = client.request(method, path, body)['number']
        back = client.request('GET', f'repos/{repo}/milestones/{number}')
        if back.get('description') != description:
            print(f'GitHub holds another description for #{number}: {back.get("description")!r}; '
                  'writing the template again', file=sys.stderr)
            client.request('PATCH', f'repos/{repo}/milestones/{number}', {'description': description})
            back = client.request('GET', f'repos/{repo}/milestones/{number}')
        problems = check(back, title, description, due, clear_due)
        if problems:
            print(f'gh-create-milestone: milestone #{number} does not match the template: '
                  + '; '.join(problems), file=sys.stderr)
            failures += 1
            continue
        show('created' if action == 'create' else 'updated', back)
    return 1 if failures else 0


def find_run(client, repo, ref, started):
    runs = client.request('GET', f'repos/{repo}/actions/workflows/{WORKFLOW}/runs'
                                 f'?event=workflow_dispatch&branch={ref}&per_page=10') or {}
    for item in runs.get('workflow_runs', []):
        created = datetime.datetime.fromisoformat(item['created_at'].replace('Z', '+00:00'))
        if created >= started:
            return item
    return None


def run_workflow(repo, versions, due, clear_due, ref, dry_run, timeout, poll):
    client = GhClient()
    inputs = {'versions': ','.join(versions)}
    if due is not None:
        inputs['due'] = due[:10]
    if clear_due:
        inputs['clear_due'] = 'true'
    if dry_run:
        print(f'would start {WORKFLOW} in {repo} on {ref or "the default branch"} with inputs:')
        print(json.dumps(inputs, indent=2))
        return 0
    if not ref:
        ref = client.request('GET', f'repos/{repo}')['default_branch']
    started = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(seconds=30)
    client.request('POST', f'repos/{repo}/actions/workflows/{WORKFLOW}/dispatches', {'ref': ref, 'inputs': inputs})
    print(f'started {WORKFLOW} on {ref}; waiting for it to finish')
    deadline = time.monotonic() + timeout
    run = None
    while True:
        run = find_run(client, repo, ref, started) if run is None else \
            client.request('GET', f'repos/{repo}/actions/runs/{run["id"]}')
        if (run and run.get('status') == 'completed') or time.monotonic() >= deadline:
            break
        time.sleep(poll)
    if not run or run.get('status') != 'completed':
        where = f': {run["html_url"]}' if run else ''
        raise Failure(f'the workflow did not finish in {timeout} seconds{where}')
    print(f'  run: {run.get("html_url", "")} ({run.get("conclusion")})')
    existing = list_milestones(client, repo)
    failures = 0 if run.get('conclusion') == 'success' else 1
    for version in versions:
        title, description = template(version)
        milestone = existing.get(title)
        if milestone is None:
            print(f'gh-create-milestone: {title} is not on GitHub after the run', file=sys.stderr)
            failures += 1
            continue
        problems = check(milestone, title, description, due, clear_due)
        if problems:
            # A repair written from here could add the same text again, so report and stop.
            print(f'gh-create-milestone: milestone #{milestone["number"]} does not match the template: '
                  + '; '.join(problems), file=sys.stderr)
            failures += 1
            continue
        show('checked', milestone)
    return 1 if failures else 0


def main(argv=None):
    parser = argparse.ArgumentParser(description='Create or update the milestones Release-v<VERSION>.')
    parser.add_argument('versions', nargs='+', metavar='VERSIONS',
                        help='0.42.0, a range such as 0.42.0..0.45.0, or a list such as 0.42.0,0.43.0')
    parser.add_argument('--due', metavar='YYYY-MM-DD', help='the due date, for one version only')
    parser.add_argument('--clear-due', action='store_true', help='remove the due date of existing milestones')
    parser.add_argument('-w', '--workflow', choices=['gh', 'api', 'action'], default='gh',
                        help='gh (default): gh api; api: the REST API with a token; action: the GitHub workflow')
    parser.add_argument('--repo', metavar='OWNER/NAME', help='default: the origin remote of the current repository')
    parser.add_argument('--ref', help='with -w action: the branch to run the workflow on (default: the default branch)')
    parser.add_argument('--timeout', type=int, default=600, help='with -w action: seconds to wait (default 600)')
    parser.add_argument('--poll', type=float, default=10, help=argparse.SUPPRESS)
    parser.add_argument('--dry-run', action='store_true', help='report what would be sent and stop')
    args = parser.parse_args(argv)

    try:
        if args.due and args.clear_due:
            raise Failure('give --due or --clear-due, not both')
        versions = parse_versions(args.versions)
        if args.due and len(versions) > 1:
            raise Failure('--due is for one version; create the range first, then give each its date')
        due = parse_due(args.due) if args.due else None
        repo = find_repo(args.repo)
        if args.workflow == 'action':
            return run_workflow(repo, versions, due, args.clear_due, args.ref, args.dry_run, args.timeout, args.poll)
        client = ApiClient() if args.workflow == 'api' else GhClient()
        return write_directly(client, repo, versions, due, args.clear_due, args.dry_run)
    except Failure as err:
        print(f'gh-create-milestone: {err}', file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
