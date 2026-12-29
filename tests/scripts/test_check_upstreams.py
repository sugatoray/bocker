"""Check scripts/check_upstreams.py and its weekly workflow, against a
stand-in for the GitHub API."""

from datetime import date
import http.server
import importlib.util
import json
from pathlib import Path
import re
import threading
import urllib.parse

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = ROOT / '.github/workflows/bocker-upstream-check.yml'
TODAY = date(2026, 12, 28)

spec = importlib.util.spec_from_file_location('check_upstreams', ROOT / 'scripts/check_upstreams.py')
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)


def release(tag, day, body='', **more):
    return {'tag_name': tag, 'published_at': f'{day}T10:00:00Z', 'body': body, 'draft': False, 'prerelease': False} | more


def advisory(affected, patched, ghsa='GHSA-aaaa-bbbb-cccc', **more):
    return {
        'ghsa_id': ghsa,
        'summary': 'A flaw',
        'severity': 'high',
        'state': 'published',
        'withdrawn_at': None,
        'vulnerabilities': [{'vulnerable_version_range': affected, 'patched_versions': patched}],
    } | more


def deny_line(ident='RUSTSEC-2026-0650', code='vulnerability', krate='serde_json', version='1.0.154'):
    return json.dumps({
        'type': 'diagnostic',
        'fields': {
            'code': code,
            'severity': 'error',
            'advisory': {'id': ident, 'title': 'Parsing can overflow the stack', 'package': krate},
            'graphs': [{'Krate': {'name': krate, 'version': version}}],
            'notes': [f'ID: {ident}', 'Solution: Upgrade to >=1.0.157 (try `cargo update -p serde_json`)'],
        },
    })


SUMMARY = json.dumps({'type': 'summary', 'fields': {'advisories': {'errors': 1}}})


class GitHub:
    """Serves `routes` and the issues of one repository, and records writes."""

    def __init__(self):
        self.routes, self.issues, self.writes, self.requests = {}, [], [], []
        self.refuse_token = False
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def answer(self, status, value):
                data = json.dumps(value).encode()
                self.send_response(status)
                self.send_header('Content-Length', str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def do_GET(self):
                url = urllib.parse.urlsplit(self.path)
                token = self.headers.get('Authorization')
                outer.requests.append((url.path, token))
                if url.path == '/repos/me/bocker/issues':
                    query = urllib.parse.parse_qs(url.query)
                    assert query['creator'] == ['github-actions[bot]'] and query['state'] == ['all']
                    self.answer(200, outer.issues)
                elif outer.refuse_token and token:
                    self.answer(403, {'message': 'Resource not accessible by integration'})
                elif url.path in outer.routes:
                    self.answer(200, outer.routes[url.path])
                else:
                    self.answer(404, {'message': 'Not Found'})

            def write(self):
                body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
                outer.writes.append((self.command, self.path, body))
                self.answer(201, {'number': 7, 'html_url': 'https://github.com/me/bocker/issues/7'})

            do_POST = do_PATCH = write

            def log_message(self, *args):
                pass

        self.server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        threading.Thread(target=self.server.serve_forever, args=(0.01,), daemon=True).start()
        self.url = f'http://127.0.0.1:{self.server.server_port}'


@pytest.fixture
def github(monkeypatch):
    server = GitHub()
    monkeypatch.setenv('GITHUB_API_URL', server.url)
    monkeypatch.setenv('GITHUB_TOKEN', 'secret')
    monkeypatch.setenv('GITHUB_REPOSITORY', 'me/bocker')
    yield server
    server.server.shutdown()


class TestPins:
    def test_reads_the_version_of_every_component(self):
        pins = check.pinned()
        assert list(pins) == ['youki', 'BuildKit', 'RootlessKit', 'vfkit', 'Rust']
        assert all(re.fullmatch(r'v?\d+\.\d+\.\d+', version) for version in pins.values())

    def test_fails_when_a_pin_is_missing(self, tmp_path):
        for name in ['build-linux.sh', 'buildkit.pins', 'vfkit.pins']:
            (tmp_path / name).write_text('nothing\n')
        with pytest.raises(SystemExit, match='youki'):
            check.pinned(tmp_path)


class TestReleases:
    def test_finds_newer_stable_releases_by_version(self):
        found = check.newer('v0.8.0', [
            release('v0.8.1', '2026-12-27'),
            release('v0.10.0', '2026-12-20'),
            release('v0.9.0', '2026-11-01'),
            release('v0.8.0', '2026-10-01'),
            release('v0.11.0-rc1', '2026-12-21'),
            release('v0.12.0', '2026-12-21', prerelease=True),
            release('v0.13.0', None, draft=True),
            release('dockerfile/1.20.0', '2026-12-21'),
        ])
        assert [item['tag_name'] for item in found] == ['v0.10.0', 'v0.9.0', 'v0.8.1']

    def test_fails_when_no_release_has_a_version(self):
        # A changed tag format must not look like "nothing new".
        with pytest.raises(SystemExit, match='no release'):
            check.newer('v0.8.0', [release('nightly', '2026-12-21')])

    def test_ready_is_the_newest_release_that_is_30_days_old(self):
        releases = [release('v0.10.0', '2026-12-20'), release('v0.9.0', '2026-11-28'), release('v0.8.1', '2026-10-01')]
        assert check.ready(releases, TODAY)['tag_name'] == 'v0.9.0'
        assert check.ready(releases[:1], TODAY) is None

    def test_only_clear_words_count_in_the_notes_of_rust(self):
        # They are long, and use words such as "safety" for the language.
        notes = release('1.102.0', '2026-12-20', '- Document safety of `escape_ascii`\n- Fix CVE-2026-2 in cargo')
        assert check.hints(notes, 'Rust') == ['Fix CVE-2026-2 in cargo']
        assert len(check.hints(notes, 'youki')) == 2

    def test_quotes_release_notes_that_mention_security_without_links_or_mentions(self):
        body = '- faster start by @someone in https://github.com/x/y/pull/1\n- fix CVE-2026-1 `now` by @someone in https://github.com/x/y/pull/2\n'
        assert check.hints(release('v1.0.0', '2026-12-20', body)) == ['fix CVE-2026-1 now']


class TestAdvisories:
    @pytest.mark.parametrize('affected, patched, expected', [
        ('<= 0.5.5', '0.5.5', 'no'),
        ('<0.9.0', '0.9.0', 'yes'),
        ('< v0.9', '', 'yes'),
        ('>= 0.8.0, < 0.8.3', '0.8.3', 'yes'),
        ('>= 0.8.1, < 0.8.3', '0.8.3', 'no'),
        ('= 0.8.0', None, 'yes'),
        ('0.8.0', None, 'yes'),
        # Two upper bounds are two ranges, so only the patched versions help.
        ('< 0.7.5, < 0.8.3', '0.7.5, 0.8.3', 'check'),
        ('< 0.6.5, < 0.7.3', '0.6.5, 0.7.3', 'no'),
        ('0.7.0, 0.8.0', None, 'check'),
        ('all versions', None, 'check'),
        ('', '', 'check'),
        (None, None, 'check'),
        ('< 0.9.0-rc1', None, 'check'),
        # The other ways in which upstreams write a range.
        ('v0.7.0 - v0.7.4', '', 'no'),
        ('v0.7.0 - v0.8.0', '', 'yes'),
        ('v0.8.1 - v0.8.4', '', 'no'),
        ('>= v0.7.0 <= v0.7.4', '', 'no'),
        ('>= v0.7.0 <= v0.8.0', '', 'yes'),
        ('< 0.7.5 < 0.8.3', '', 'check'),
        ('v0.7.0 - v0.9.0-rc1', '', 'check'),
        # Without an upper bound, the patched versions are the upper bound.
        ('>= 0.6.0', '0.7.1+', 'no'),
        ('>= 0.6.0', '0.8.0', 'no'),
        ('>= 0.6.0', '> 0.8.0', 'yes'),
        ('>= 0.6.0', '0.8.1+', 'yes'),
        ('>= 0.6.0', '0.7.1, 0.8.1', 'yes'),
        ('>= 0.6.0', '', 'yes'),
        ('>= 0.6.0', 'the next release', 'yes'),
        # An upper bound that contradicts the patched versions wins.
        ('< 0.9.0', '0.7.1', 'yes'),
        ('= 0.8.0', '0.7.1', 'yes'),
        ('all versions', '0.7.1+', 'no'),
        ('all versions', '> 0.8.0', 'check'),
    ])
    def test_affects(self, affected, patched, expected):
        assert check.affects('v0.8.0', advisory(affected, patched)) == expected

    @pytest.mark.parametrize('affected, patched, last_affected', [
        ('v0.26.0 - v0.34.1', 'v0.34.2+', 'v0.34.1'),  # GHSA-2fqp-xg6f-v7gj
        ('>= v0.28.0 <= v0.33.0', '> v0.33.1', 'v0.33.0'),  # GHSA-p3rc-w3hc-pqvv
        ('>= 0.31.0', 'v0.33.1+', 'v0.33.0'),  # GHSA-2f5p-x9ph-g97x
        ('v0.30.0 - v0.31.1', 'v0.31.2+', 'v0.31.1'),  # GHSA-hw3h-2gp9-cxpv
    ])
    def test_reads_the_advisories_of_buildkit(self, affected, patched, last_affected):
        # The first run reported all four for v0.35.2, which has the fixes.
        assert check.affects('v0.35.2', advisory(affected, patched)) == 'no'
        assert check.affects(last_affected, advisory(affected, patched)) == 'yes'

    def test_the_worst_answer_of_several_packages_counts(self):
        both = advisory('< 0.5', '0.5')
        both['vulnerabilities'] += advisory('< 0.9', '0.9')['vulnerabilities']
        assert check.affects('v0.8.0', both) == 'yes'
        assert check.affects('v0.8.0', advisory('', '', vulnerabilities=[])) == 'check'

    def test_withdrawn_advisories_do_not_count(self):
        assert check.affects('v0.8.0', advisory('< 0.9', '0.9', withdrawn_at='2026-12-01T00:00:00Z')) == 'no'


class TestCrates:
    def test_reads_the_flaws_cargo_deny_reports(self):
        assert check.flaws('\n'.join([deny_line(), deny_line(), SUMMARY])) == [
            ('RUSTSEC-2026-0650', 'serde_json 1.0.154', 'Parsing can overflow the stack', '>=1.0.157')
        ]
        assert check.flaws(SUMMARY) == []

    def test_fails_when_cargo_deny_did_not_finish(self):
        log = json.dumps({'type': 'log', 'fields': {'level': 'ERROR', 'message': 'failed to fetch advisory database'}})
        with pytest.raises(SystemExit, match='failed to fetch advisory database'):
            check.flaws(log)


def serve(github, youki_releases=(), youki_advisories=()):
    pins = check.pinned()
    for name, repo in check.COMPONENTS.items():
        github.routes[f'/repos/{repo}/releases'] = [release(pins[name], '2026-01-01')]
        github.routes[f'/repos/{repo}/security-advisories'] = []
    github.routes['/repos/youki-dev/youki/releases'] += youki_releases
    github.routes['/repos/youki-dev/youki/security-advisories'] += youki_advisories


class TestReport:
    def test_nothing_new(self, github):
        serve(github)
        keys, text = check.report(TODAY, [])
        assert keys == []
        assert 'up to date' in text

    def test_lists_every_kind_of_finding(self, github):
        serve(github, [release('v90.0.0', '2026-12-22', '- fix a container escape')], [advisory('< 90.0.0', '90.0.0')])
        keys, text = check.report(TODAY, check.flaws(deny_line() + '\n' + SUMMARY))
        assert keys == [
            'advisory youki GHSA-aaaa-bbbb-cccc',
            'crate serde_json 1.0.154 RUSTSEC-2026-0650',
            'release youki v90.0.0',
        ]
        assert 'https://github.com/youki-dev/youki/security/advisories/GHSA-aaaa-bbbb-cccc' in text
        assert 'https://rustsec.org/advisories/RUSTSEC-2026-0650' in text
        assert 'https://github.com/youki-dev/youki/releases/tag/v90.0.0' in text
        assert '2026-12-22' in text and '2027-01-21' in text
        assert 'fix a container escape' in text

    def test_a_release_that_becomes_ready_is_a_new_finding(self, github):
        serve(github, [release('v90.0.0', '2026-11-01')])
        assert check.report(TODAY, [])[0] == ['ready youki v90.0.0', 'release youki v90.0.0']

    def test_text_from_upstream_cannot_mention_people_or_add_markup(self, github):
        nasty = 'x` @victim <!-- --> [a](http://evil) security'
        serve(github, [release('v90.0.0', '2026-12-22', nasty)], [advisory('< 90', '@victim`', summary=nasty)])
        text = check.report(TODAY, [])[1]
        outside = re.sub(r'`[^`\n]*`', '', text)
        assert '@' not in outside and 'evil' not in outside
        assert '<!--' not in outside

    def test_an_upstream_that_does_not_answer_is_an_error(self, github):
        serve(github)
        del github.routes['/repos/moby/buildkit/releases']
        with pytest.raises(SystemExit, match='moby/buildkit/releases'):
            check.report(TODAY, [])

    def test_reads_without_the_token_when_github_refuses_it(self, github):
        serve(github)
        github.refuse_token = True
        assert check.report(TODAY, [])[0] == []
        assert github.requests[0][1] and github.requests[1][1] is None


def issue(keys, state='open', number=5, body='Old text', **more):
    return {'number': number, 'state': state, 'html_url': 'u', 'body': body + check.marker(keys)} | more


class TestIssue:
    def test_opens_one_issue_with_the_findings(self, github):
        check.sync(['release youki v0.9.0'], 'Text')
        [(method, path, body)] = github.writes
        assert (method, path) == ('POST', '/repos/me/bocker/issues')
        assert body['title'] == check.TITLE
        assert body['body'] == 'Text' + check.marker(['release youki v0.9.0'])

    def test_no_issue_without_findings(self, github):
        check.sync([], 'Text')
        assert github.writes == []

    def test_a_new_finding_gets_a_comment_and_the_text_is_updated(self, github):
        github.issues = [issue(['release youki v0.9.0'])]
        check.sync(['release youki v0.9.0', 'release vfkit v0.7.0'], 'Text')
        comment, update = github.writes
        assert comment[:2] == ('POST', '/repos/me/bocker/issues/5/comments')
        assert 'vfkit v0.7.0' in comment[2]['body'] and 'youki' not in comment[2]['body']
        assert update[:2] == ('PATCH', '/repos/me/bocker/issues/5')
        assert 'state' not in update[2]

    def test_known_findings_only_update_the_text(self, github):
        github.issues = [issue(['release youki v0.9.0'])]
        check.sync(['release youki v0.9.0'], 'Text')
        assert [write[0] for write in github.writes] == ['PATCH']

    def test_closes_the_issue_when_nothing_is_left(self, github):
        github.issues = [issue(['release youki v0.9.0'])]
        check.sync([], 'Text')
        assert github.writes[-1][2]['state'] == 'closed'

    def test_an_issue_that_someone_closed_stays_closed(self, github):
        github.issues = [issue(['release youki v0.9.0'], state='closed')]
        check.sync(['release youki v0.9.0'], 'Text')
        assert github.writes == []

    def test_a_new_finding_after_a_closed_issue_opens_a_new_one(self, github):
        github.issues = [issue(['release youki v0.9.0'], state='closed')]
        check.sync(['release youki v0.9.0', 'advisory youki GHSA-aaaa-bbbb-cccc'], 'Text')
        assert [write[:2] for write in github.writes] == [('POST', '/repos/me/bocker/issues')]

    def test_ignores_pull_requests_and_other_issues(self, github):
        github.issues = [issue(['release youki v0.9.0'], pull_request={}), {'number': 1, 'state': 'open', 'body': None}]
        check.sync(['release youki v0.9.0'], 'Text')
        assert [write[:2] for write in github.writes] == [('POST', '/repos/me/bocker/issues')]


class TestWorkflow:
    def test_runs_weekly_and_may_only_write_issues(self):
        workflow = yaml.safe_load(WORKFLOW.read_text())
        triggers = workflow[True]  # YAML 1.1 reads the key `on` as true
        [schedule] = triggers['schedule']
        minute, _, day, month, weekday = schedule['cron'].split()
        assert minute != '0' and (day, month) == ('*', '*') and weekday.isdigit()
        assert 'workflow_dispatch' in triggers
        assert workflow['permissions'] == {'contents': 'read', 'issues': 'write'}
        [job] = workflow['jobs'].values()
        assert 'permissions' not in job
        [run] = [step for step in job['steps'] if 'scripts/check_upstreams.py --issue' in step.get('run', '')]
        # Without `shell: bash` there is no pipefail, and tee hides a failure.
        assert run['shell'] == 'bash'
