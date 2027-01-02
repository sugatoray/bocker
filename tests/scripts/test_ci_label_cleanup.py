"""Check that a label other than run-ci doesn't hide a CI run on its pull request.

GitHub starts a workflow for every label and shows only its newest run on the
pull request, so an all-skipped run would hide the one that run-ci started.
"""

from pathlib import Path
import json
import os
import re
import shutil
import subprocess

import pytest
import yaml

WORKFLOWS = Path(__file__).resolve().parents[2] / '.github/workflows'
CLEANUP = WORKFLOWS / 'bocker-ci-label.yml'

# Stands in for gh: lists the runs in runs.json, and records each deletion.
FAKE_GH = """#!/bin/sh
case "$*" in
  *DELETE*) echo "$*" >> deleted.txt; exit "${DELETE_STATUS:-0}" ;;
  *bocker-desktop.yml/runs*) echo "$*" >> listed.txt; cat runs.json ;;
  *) echo "$*" >> listed.txt; echo '{"workflow_runs": []}' ;;
esac
"""


def triggers(workflow):
    return workflow[True]  # YAML 1.1 reads the key `on` as true


def cleanup_job():
    return yaml.safe_load(CLEANUP.read_text())['jobs']['cleanup']


def run_cleanup(folder, runs, **env):
    gh = folder / 'gh'
    gh.write_text(FAKE_GH)
    gh.chmod(0o755)
    (folder / 'runs.json').write_text(json.dumps({'workflow_runs': runs}))
    [step] = cleanup_job()['steps']
    result = subprocess.run(
        ['bash', '-eo', 'pipefail', '-c', step['run']], cwd=folder, capture_output=True, text=True,
        env={'PATH': f'{folder}:{os.environ["PATH"]}', 'GITHUB_REPOSITORY': 'o/r', 'HEAD_SHA': 'abc',
             'WORKFLOWS': step['env']['WORKFLOWS'], 'PASSES': '1', 'PAUSE': '0', **env})
    deleted = folder / 'deleted.txt'
    return result, deleted.read_text().splitlines() if deleted.exists() else []


needs_jq = pytest.mark.skipif(not shutil.which('jq'), reason='jq is not installed')


@needs_jq
def test_deletes_only_the_skipped_runs(tmp_path):
    runs = [
        {'id': 1, 'status': 'completed', 'conclusion': 'skipped'},
        {'id': 2, 'status': 'in_progress', 'conclusion': None},
        {'id': 3, 'status': 'queued', 'conclusion': None},
        {'id': 4, 'status': 'completed', 'conclusion': 'success'},
        {'id': 5, 'status': 'completed', 'conclusion': 'failure'},
        {'id': 6, 'status': 'completed', 'conclusion': 'cancelled'},
    ]
    result, deleted = run_cleanup(tmp_path, runs)
    assert result.returncode == 0, result.stderr
    assert deleted == ['api -X DELETE repos/o/r/actions/runs/1']
    listed = (tmp_path / 'listed.txt').read_text().splitlines()
    # One list for each workflow that the cleanup covers.
    [step] = cleanup_job()['steps']
    assert len(listed) == len(step['env']['WORKFLOWS'].split())
    assert all('event=pull_request' in line and 'head_sha=abc' in line for line in listed)


@needs_jq
def test_a_run_that_is_already_gone_is_only_a_warning(tmp_path):
    runs = [{'id': i, 'status': 'completed', 'conclusion': 'skipped'} for i in (1, 2)]
    result, deleted = run_cleanup(tmp_path, runs, DELETE_STATUS='1')
    assert result.returncode == 0, result.stderr
    assert len(deleted) == 2
    assert '::warning::' in result.stdout


def test_covers_every_workflow_that_a_label_starts():
    labelled = {
        file.name for file in WORKFLOWS.glob('*.yml')
        if 'labeled' in ((triggers(yaml.safe_load(file.read_text())) or {}).get('pull_request') or {}).get('types', [])
    }
    [step] = cleanup_job()['steps']
    assert labelled - {CLEANUP.name} == set(step['env']['WORKFLOWS'].split())


def test_can_delete_runs():
    assert cleanup_job()['permissions'] == {'actions': 'write'}


def evaluate(expression, github):
    """Evaluate the few parts of GitHub's expression language that these workflows use."""
    def lookup(match):
        value = github
        for key in match[0].split('.')[1:]:
            value = (value or {}).get(key)
        return repr(value)

    parts = re.split(r"('[^']*')", expression)  # leaves the quoted strings alone
    for i in range(0, len(parts), 2):
        part = re.sub(r'\bgithub(\.\w+)+', lookup, parts[i])
        parts[i] = re.sub(r'!(?!=)', ' not ', part.replace('&&', ' and ').replace('||', ' or '))
    return eval(' '.join(''.join(parts).split()), {
        'contains': lambda items, item: item in items,
        'startsWith': lambda text, start: (text or '').startswith(start),
        'fromJSON': json.loads,
    })


def group(workflow, github):
    return re.sub(r'\$\{\{(.*?)\}\}', lambda m: str(evaluate(m[1], github)), workflow['concurrency']['group'], flags=re.S)


REPOSITORY = {'repository': 'o/r', 'run_id': 99}


def label(name, pr=7, repo='o/r'):
    return {**REPOSITORY, 'event_name': 'pull_request', 'event': {
        'label': {'name': name}, 'pull_request': {'number': pr, 'head': {'repo': {'full_name': repo}}}}}


def comment(body, who='OWNER', number=7, on_pr=True):
    issue = {'number': number, 'pull_request': {'url': 'u'} if on_pr else None}
    return {**REPOSITORY, 'event_name': 'issue_comment', 'event': {
        'comment': {'body': body, 'author_association': who}, 'issue': issue}}


@pytest.mark.parametrize('name', ['bocker-desktop.yml', 'bocker-lint.yml'])
def test_only_run_ci_and_stop_ci_reach_the_run_of_a_pull_request(name):
    workflow = yaml.safe_load((WORKFLOWS / name).read_text())
    assert workflow['concurrency']['cancel-in-progress'] is True
    running = group(workflow, label('run-ci'))
    starts = lambda event: bool(evaluate(workflow['jobs']['gate']['if'], event))

    for event in [label('run-ci'), comment('/run-ci'), comment('/run-ci', 'COLLABORATOR')]:
        assert group(workflow, event) == running
        assert starts(event)
    for event in [label('stop-ci'), comment('/stop-ci'), comment('/stop-ci please', 'MEMBER')]:
        assert group(workflow, event) == running
        assert not starts(event)
    # Anyone can comment on a public repository, so these must not cancel CI.
    for event in [label('bug'), comment('Looks good'), comment('see /stop-ci'),
                  *(comment(body, who) for body in ('/run-ci', '/stop-ci') for who in ('NONE', 'CONTRIBUTOR'))]:
        assert group(workflow, event) != running
        assert not starts(event)
    for event in [label('stop-ci', pr=8), comment('/stop-ci', number=8)]:
        assert group(workflow, event) != running


def test_the_label_workflow_runs_the_right_job():
    workflow = yaml.safe_load(CLEANUP.read_text())
    jobs = lambda event: {name for name, job in workflow['jobs'].items() if evaluate(job['if'], event)}
    assert jobs(label('bug')) == {'cleanup'}
    assert jobs(label('stop-ci')) == {'cleanup', 'stop'}
    assert jobs(comment('/stop-ci')) == {'stop'}
    for event in [label('run-ci'), label('bug', repo='fork/r'), label('stop-ci', repo='fork/r'), comment('/run-ci'),
                  comment('Hello'), comment('/stop-ci', 'NONE'), comment('/stop-ci', on_pr=False)]:
        assert jobs(event) == set()
    # Only a cleanup may cancel a cleanup.
    cleanup = group(workflow, label('bug'))
    assert group(workflow, label('documentation')) == cleanup
    for event in [label('run-ci'), label('stop-ci'), comment('Hello'), comment('/stop-ci')]:
        assert group(workflow, event) != cleanup


def test_stop_ci_removes_both_labels(tmp_path):
    job = yaml.safe_load(CLEANUP.read_text())['jobs']['stop']
    assert job['permissions'] == {'pull-requests': 'write'}
    [step] = job['steps']
    gh = tmp_path / 'gh'
    gh.write_text(FAKE_GH)
    gh.chmod(0o755)
    # Either label can be gone already, so a failed removal is only a warning.
    result = subprocess.run(
        ['bash', '-e', '-c', step['run']], cwd=tmp_path, capture_output=True, text=True,
        env={'PATH': f'{tmp_path}:{os.environ["PATH"]}', 'GITHUB_REPOSITORY': 'o/r', 'PR': '7', 'DELETE_STATUS': '1'})
    assert result.returncode == 0, result.stderr
    assert (tmp_path / 'deleted.txt').read_text().splitlines() == [
        'api -X DELETE repos/o/r/issues/7/labels/stop-ci --silent',
        'api -X DELETE repos/o/r/issues/7/labels/run-ci --silent',
    ]
