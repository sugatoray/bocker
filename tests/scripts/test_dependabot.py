"""Check .github/dependabot.yml, because GitHub reports a mistake in it only after a merge."""

from pathlib import Path

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[2]
CONFIG = ROOT / '.github/dependabot.yml'
# What each entry updates, below its directory.
FILES = {
    'github-actions': '.github/workflows/bocker-desktop.yml',
    'cargo': 'Cargo.lock',
    'uv': 'uv.lock',
}


def updates():
    config = yaml.safe_load(CONFIG.read_text())
    assert config['version'] == 2
    return {entry['package-ecosystem']: entry for entry in config['updates']}


def test_covers_only_what_nothing_else_updates():
    # npm: the packages pin each other, and the sync script sets those versions.
    # rust-toolchain: the upstream check reports it.
    assert updates().keys() == FILES.keys()


@pytest.mark.parametrize('ecosystem', FILES)
def test_each_directory_holds_the_files_to_update(ecosystem):
    directory = updates()[ecosystem]['directory']
    assert directory.startswith('/')
    assert (ROOT / directory.lstrip('/') / FILES[ecosystem]).is_file()


@pytest.mark.parametrize('ecosystem', FILES)
def test_opens_one_pull_request_a_month_for_versions_older_than_30_days(ecosystem):
    entry = updates()[ecosystem]
    assert entry['schedule']['interval'] == 'monthly'
    assert entry['cooldown'] == {'default-days': 30}
    assert [group['patterns'] for group in entry['groups'].values()] == [['*']]


def test_commit_subjects_are_conventional():
    prefixes = {name: entry['commit-message'] for name, entry in updates().items()}
    assert prefixes == {
        'github-actions': {'prefix': 'ci', 'include': 'scope'},
        'cargo': {'prefix': 'build', 'include': 'scope'},
        'uv': {'prefix': 'build', 'include': 'scope'},
    }
