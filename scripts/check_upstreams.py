"""Look for new releases and security problems of the programs that Bocker ships.

Usage: check_upstreams.py [--issue]

It compares the pinned versions of youki, BuildKit, RootlessKit, vfkit and the
Rust that compiles Bocker with their GitHub releases and security advisories. It also runs cargo-deny
(`make tools`) on the crates that Bocker's youki is built from. It prints a
report. With --issue it keeps one GitHub issue in GITHUB_REPOSITORY up to date,
as .github/workflows/bocker-upstream-check.yml does every week.

If a source doesn't answer, it stops with an error and leaves the issue alone:
a failed check must not look like "nothing new".
"""

from datetime import date, datetime, timedelta, timezone
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / 'src/packages/bocker/scripts'
COMPONENTS = {
    'youki': 'youki-dev/youki',
    'BuildKit': 'moby/buildkit',
    'RootlessKit': 'rootless-containers/rootlesskit',
    'vfkit': 'crc-org/vfkit',
    'Rust': 'rust-lang/rust',
}
# The file, from SCRIPTS, and the text that hold each pinned version.
PINS = {
    'youki': ('build-linux.sh', r'youki/tar\.gz/refs/tags/(v[\d.]+)'),
    'BuildKit': ('buildkit.pins', r'^buildkit_version=(v[\d.]+)$'),
    'RootlessKit': ('buildkit.pins', r'^rootlesskit_version=(v[\d.]+)$'),
    'vfkit': ('vfkit.pins', r'^vfkit_version=(v[\d.]+)$'),
    'Rust': ('../../../../rust-toolchain.toml', r'^channel = "([\d.]+)"'),
}
# How long to wait before Bocker moves to a normal release.
WAIT = timedelta(days=30)
TITLE = 'Updates and security problems in the programs that Bocker ships'
GUIDE = 'https://github.com/sugatoray/bocker/blob/HEAD/meta/MAINTAINERS.md#updates-of-the-bundled-programs'
# Words in release notes that deserve a look. Security fixes don't always get
# an advisory, or say that they are one.
SECURITY = re.compile(r'CVE-\d|GHSA-|secur|vulnerab|escape|symlink|safety|privilege', re.I)
# Rust's notes are long, and use some of these words for the language itself.
CLEARLY_SECURITY = re.compile(r'CVE-\d|GHSA-|secur|vulnerab', re.I)
# The targets and features of scripts/build-linux.sh.
DENY = """\
[graph]
targets = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]
exclude-dev = true
[advisories]
unmaintained = "none"
yanked = "allow"
git-fetch-with-cli = true
"""


def pinned(scripts=SCRIPTS):
    found = {}
    for name, (file, pattern) in PINS.items():
        match = re.search(pattern, (scripts / file).read_text(), re.M)
        if not match:
            sys.exit(f'{file} has no version for {name}')
        found[name] = match[1]
    return found


def parse(text):
    """'v1.2.3' as (1, 2, 3), or None if it isn't a plain version."""
    match = re.fullmatch(r'v?(\d+)(?:\.(\d+))?(?:\.(\d+))?', text.strip())
    return match and tuple(int(part or 0) for part in match.groups())


def call(method, path, body=None):
    """Call the GitHub API. Reads try again without the token if GitHub refuses
    it, because the token of a workflow belongs to one repository."""
    url = os.environ.get('GITHUB_API_URL', 'https://api.github.com') + path
    token = os.environ.get('GITHUB_TOKEN')
    error = None
    for auth in [token, None] if token and method == 'GET' else [token]:
        headers = {'Accept': 'application/vnd.github+json', 'User-Agent': 'bocker-upstream-check'}
        if auth:
            headers['Authorization'] = f'Bearer {auth}'
        data = None if body is None else json.dumps(body).encode()
        try:
            with urllib.request.urlopen(urllib.request.Request(url, data, headers, method=method), timeout=60) as reply:
                return json.load(reply)
        except urllib.error.HTTPError as failure:
            error = f'{failure.code} {failure.read(300).decode(errors="replace")}'
            if failure.code not in (401, 403, 404):
                break
        except (urllib.error.URLError, TimeoutError) as failure:
            error = failure
            break
    sys.exit(f'{method} {path} failed: {error}')


def newer(version, releases):
    """The stable releases above `version`, newest version first."""
    stable = [r for r in releases if re.fullmatch(r'v?\d+\.\d+\.\d+', r['tag_name']) and not (r['draft'] or r['prerelease'])]
    if not stable:
        sys.exit(f'no release has a version like {version}')
    above = [r for r in stable if parse(r['tag_name']) > parse(version)]
    return sorted(above, key=lambda r: parse(r['tag_name']), reverse=True)


def day(release):
    return date.fromisoformat(release['published_at'][:10])


def ready(releases, today):
    """The newest release that is old enough to move to."""
    return next((r for r in releases if day(r) + WAIT <= today), None)


def quote(text, limit=160):
    """Text from upstream, in a code span: there it can't mention people, make
    links or add markup to the issue."""
    text = ' '.join(re.sub(r'`', '', str(text or '')).split())
    return f'`{text[: limit - 1] + "…" if len(text) > limit else text}`' if text else 'not given'


def hints(release, name=None):
    """The lines of the release notes that mention security."""
    lines, words = [], CLEARLY_SECURITY if name == 'Rust' else SECURITY
    for line in (release['body'] or '').splitlines():
        # GitHub's own notes end each line in "by @author in URL".
        line = re.sub(r' by @\S+ in https?://\S+$', '', line.strip()).lstrip('-*# ').replace('`', '')
        if words.search(line):
            lines.append(line)
    return lines


def bounds(text):
    """'>= 1.0, < 1.2', '>= 1.0 < 1.2' or '1.0 - 1.2' as [(sign, version)], or
    None if the text is anything else. GitHub lets people write what they like
    here."""
    text = re.sub(r'^\s*(v?[\d.]+)\s+[-–]\s+(v?[\d.]+)\s*$', r'>= \1, <= \2', text or '')
    found = []
    for part in re.sub(r'(?<=[\d.])\s+(?=[<>=])', ', ', text).split(','):
        match = re.fullmatch(r'\s*(<=|>=|<|>|=)?\s*(v?[\d.]+)\s*', part)
        if not match or not parse(match[2]):
            return None
        found.append((match[1] or '=', parse(match[2])))
    # One lower and one upper bound at most. More are several ranges.
    kinds = [sign[0] for sign, _ in found]
    if len(kinds) != len(set(kinds)) or ('=' in kinds and len(kinds) > 1):
        return None
    return found


def fixed_in(version, text):
    """Whether `version` has the fix, from patched versions such as '1.2.3',
    '1.1.9, 1.2.3', '1.2.3+' or '> 1.2.2'. False also if the text is anything
    else."""
    for part in (text or '').split(','):
        match = re.fullmatch(r'\s*(>=|>)?\s*(v?[\d.]+)\+?\s*', part)
        if not match or not parse(match[2]):
            return False
        if version < parse(match[2]) or (match[1] == '>' and version == parse(match[2])):
            return False
    return True


def affects(version, advisory):
    """'yes', 'no', or 'check' when the advisory doesn't say it clearly."""
    if advisory.get('withdrawn_at') or advisory.get('state') != 'published':
        return 'no'
    version, answers = parse(version), set()
    tests = {
        '<': version.__lt__, '<=': version.__le__, '>': version.__gt__, '>=': version.__ge__, '=': version.__eq__,
    }
    for item in advisory.get('vulnerabilities') or [{}]:
        limits = bounds(item.get('vulnerable_version_range'))
        answer = 'check' if limits is None else 'yes' if all(tests[sign](bound) for sign, bound in limits) else 'no'
        # A range that isn't clear, or that has no end, such as '>= 1.0', ends
        # where the fix came out.
        if all(sign[0] == '>' for sign, _ in limits or []) and fixed_in(version, item.get('patched_versions')):
            answer = 'no'
        answers.add(answer)
    return next(answer for answer in ('yes', 'check', 'no') if answer in answers)


def flaws(output):
    """(advisory, crate, title, fixed versions) from cargo-deny's JSON lines."""
    found, finished, errors = {}, False, []
    for line in output.splitlines():
        try:
            entry = json.loads(line)
        except ValueError:
            errors.append(line)
            continue
        fields = entry['fields']
        if entry['type'] == 'summary':
            finished = True
        elif entry['type'] == 'log':
            errors.append(fields['message'])
        elif advisory := fields.get('advisory'):
            crate = fields['graphs'][0]['Krate']
            fixed = re.search(r'Solution: Upgrade to (.+?) \(try', '\n'.join(fields.get('notes', [])))
            key = advisory['id'], f'{crate["name"]} {crate["version"]}'
            found[key] = (*key, advisory['title'], fixed[1] if fixed else None)
    # It exits with 1 for a flaw and for a failure, but only a finished run
    # has a summary.
    if not finished:
        sys.exit('cargo-deny failed: ' + '\n'.join(errors))
    return sorted(found.values(), key=lambda flaw: (flaw[1], flaw[0]))


def youki_flaws(version):
    with tempfile.TemporaryDirectory() as tmp:
        source, config = Path(tmp, 'youki'), Path(tmp, 'deny.toml')
        config.write_text(DENY)
        clone = ['git', '-c', 'advice.detachedHead=false', 'clone', '--quiet', '--depth', '1', '--branch', version]
        subprocess.run([*clone, f'https://github.com/{COMPONENTS["youki"]}', source], check=True)
        # youki's own rust-toolchain.toml must not pick the toolchain.
        deny = ['cargo', f'+{pinned()["Rust"]}', 'deny', '--manifest-path', source / 'crates/youki/Cargo.toml']
        deny += ['--features', 'v2,seccomp', '--format', 'json', 'check', '--config', config, 'advisories']
        return flaws(subprocess.run(deny, stderr=subprocess.PIPE, text=True, cwd=tmp).stderr)


def report(today, crates):
    """The findings as sorted keys, which say what is new since the last run,
    and as Markdown."""
    keys, security, updates, notes = [], [], [], []
    pins = pinned()
    for name, repo in COMPONENTS.items():
        version = pins[name]
        for item in call('GET', f'/repos/{repo}/security-advisories?per_page=100'):
            answer, ident = affects(version, item), item['ghsa_id']
            if answer == 'no' or not re.fullmatch(r'GHSA(-\w{4}){3}', ident):
                continue
            keys.append(f'advisory {name} {ident}')
            verdict = 'affects' if answer == 'yes' else 'may affect (check it by hand)'
            ranges = item.get('vulnerabilities') or [{}]
            affected = ', '.join(quote(entry.get('vulnerable_version_range')) for entry in ranges)
            fixed = ', '.join(quote(entry.get('patched_versions')) for entry in ranges)
            security.append(
                f'- [{ident}](https://github.com/{repo}/security/advisories/{ident}) {verdict} **{name} {version}**: '
                f'{quote(item["summary"])}. Severity: {quote(item.get("severity"))}. Affected: {affected}. Fixed in: {fixed}.'
            )
        found = newer(version, call('GET', f'/repos/{repo}/releases?per_page=100'))
        if not found:
            continue
        latest, usable = found[0], ready(found, today)
        keys.append(f'release {name} {latest["tag_name"]}')
        if usable:
            keys.append(f'ready {name} {usable["tag_name"]}')
        link = f'https://github.com/{repo}/releases'
        when = f'{usable["tag_name"]} now' if usable else f'{latest["tag_name"]} from {day(latest) + WAIT}'
        updates.append(f'| {name} | {version} | [{latest["tag_name"]}]({link}/tag/{latest["tag_name"]}) | {day(latest)} | {when} |')
        lines = [(r['tag_name'], hint) for r in found for hint in hints(r, name)]
        notes += [f'- {name} {tag}: {quote(hint)}' for tag, hint in lines[:10]]
        if len(lines) > 10:
            notes.append(f'- {name}: {len(lines) - 10} more in its [release notes]({link})')
    text = []
    if security:
        text += ['## Security advisories', '', *security, '']
    if crates:
        text += ['## Flaws in the crates of youki', '', f'Bocker builds youki {pins["youki"]} with these crates. Not every flaw can be reached through youki.', '']
        for ident, crate, title, fixed in crates:
            keys.append(f'crate {crate} {ident}')
            text.append(f'- [{ident}](https://rustsec.org/advisories/{ident}) in **{crate}**: {quote(title)}. Fixed in: {quote(fixed)}.')
        text.append('')
    if updates:
        text += ['## New releases', '', '| Program | Bocker has | Latest | Released | Move to |', '| --- | --- | --- | --- | --- |', *updates, '']
    if notes:
        text += ['Release notes that mention security, which may matter before the wait is over:', '', *notes, '']
    if not keys:
        text = ['Everything that Bocker ships or is built with is up to date.', '']
    text += [f'Last check: {today}. The [maintainer guide]({GUIDE}) says how to update each program.', '']
    return sorted(keys), '\n'.join(text)


def marker(keys):
    return f'\n<!-- bocker-upstream-check: {json.dumps(keys)} -->\n'


def sync(keys, text):
    """Keep one issue. A comment, which GitHub sends as a notification, comes
    only for a new finding. An issue that a person closed stays closed until
    there is a new finding."""
    issues = f'/repos/{os.environ["GITHUB_REPOSITORY"]}/issues'
    # Anyone can write the marker into an issue, so only the workflow's count.
    issue, known = None, set()
    for item in call('GET', f'{issues}?creator=github-actions%5Bbot%5D&state=all&per_page=100'):
        match = re.search(r'<!-- bocker-upstream-check: (\[.*\]) -->', item['body'] or '')
        if match and 'pull_request' not in item:
            issue, known = item, set(json.loads(match[1]))
            break
    new, body = [key for key in keys if key not in known], text + marker(keys)
    if issue and issue['state'] == 'open':
        path = f'{issues}/{issue["number"]}'
        if new:
            call('POST', f'{path}/comments', {'body': 'New since the last check:\n\n' + '\n'.join(f'- {key}' for key in new)})
        call('PATCH', path, {'body': body} if keys else {'body': body, 'state': 'closed'})
        print(f'Updated {issue["html_url"]}', file=sys.stderr)
    elif new:
        print(f'Opened {call("POST", issues, {"title": TITLE, "body": body})["html_url"]}', file=sys.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--issue', action='store_true', help='keep the GitHub issue in GITHUB_REPOSITORY up to date')
    options = parser.parse_args()
    keys, text = report(datetime.now(timezone.utc).date(), youki_flaws(pinned()['youki']))
    print(text)
    if options.issue:
        sync(keys, text)


if __name__ == '__main__':
    main()
