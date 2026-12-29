"""Check that a label other than run-ci doesn't hide a CI run on its pull request.

GitHub starts a workflow for every label and shows only its newest run on the
pull request, so an all-skipped run would hide the one that run-ci started.
"""

from pathlib import Path
import json
import os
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
    assert len(listed) == 2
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


def test_runs_only_for_other_labels_and_can_delete_runs():
    job = cleanup_job()
    assert "github.event.label.name != 'run-ci'" in job['if']
    assert job['permissions'] == {'actions': 'write'}


@pytest.mark.parametrize('name', ['bocker-desktop.yml', 'bocker-lint.yml'])
def test_stop_ci_cancels_the_run_of_its_pull_request_and_starts_none(name):
    workflow = yaml.safe_load((WORKFLOWS / name).read_text())
    group = workflow['concurrency']['group']
    # The labels that share the group of the pull request's runs.
    assert """contains(fromJSON('["run-ci", "stop-ci"]'), github.event.label.name)""" in group
    assert 'github.event.pull_request.number || github.event.issue.number' in group
    assert workflow['concurrency']['cancel-in-progress'] is True
    gate = workflow['jobs']['gate']['if']
    assert "github.event.label.name == 'run-ci'" in gate
    assert 'stop-ci' not in gate


def test_stop_ci_removes_both_labels(tmp_path):
    job = yaml.safe_load(CLEANUP.read_text())['jobs']['stop']
    assert "github.event.label.name == 'stop-ci'" in job['if']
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
