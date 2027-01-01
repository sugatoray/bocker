"""Check the Git hook .githooks/pre-commit and `make hooks`, in scratch repositories.

A stand-in `fmt-check` fails on files that contain BAD, so these tests need
neither rustfmt nor Biome.
"""

import os
from pathlib import Path
import shutil
import subprocess

import pytest

ROOT = Path(__file__).resolve().parents[2]
MAKEFILE = """\
fmt-check:
\t@echo ran >> "$(FMT_LOG)"
\t@! grep -rn BAD "$(CURDIR)/src"
"""


class Repository:
    def __init__(self, path):
        self.path = path
        self.log = path.parent / 'fmt.log'
        self.scratch = path.parent / 'tmp'
        self.scratch.mkdir()
        # Git sets GIT_DIR and others when these tests run from a hook.
        self.env = {k: v for k, v in os.environ.items() if not k.startswith(('GIT_', 'MAKE'))} | {
            'FMT_LOG': str(self.log),
            'TMPDIR': str(self.scratch),
            'GIT_CONFIG_GLOBAL': os.devnull,
            'GIT_CONFIG_NOSYSTEM': '1',
        }
        for who in ['AUTHOR', 'COMMITTER']:
            self.env |= {f'GIT_{who}_NAME': 'Test', f'GIT_{who}_EMAIL': 'test@example.com'}

    def run(self, *command, cwd=None):
        return subprocess.run(command, cwd=cwd or self.path, env=self.env, capture_output=True, text=True)

    def git(self, *args, cwd=None):
        result = self.run('git', *args, cwd=cwd)
        assert result.returncode == 0, result.stderr
        return result.stdout

    def write(self, name, text):
        file = self.path / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def commit(self, *args, cwd=None):
        return self.run('git', 'commit', '-m', 'change', *args, cwd=cwd)

    def checks(self):
        return self.log.read_text().count('ran') if self.log.exists() else 0


@pytest.fixture
def repository(tmp_path):
    path = tmp_path / 'repository'
    path.mkdir()
    repo = Repository(path)
    repo.git('init', '-q')
    shutil.copytree(ROOT / '.githooks', path / '.githooks')
    repo.write('Makefile', MAKEFILE)
    repo.write('src/main.rs', 'good\n')
    repo.git('add', '.')
    repo.git('commit', '-qm', 'start')
    result = repo.run('make', '-f', str(ROOT / 'Makefile'), 'hooks')
    assert result.returncode == 0, result.stderr
    return repo


def test_the_hook_is_executable_in_git():
    listed = subprocess.run(['git', 'ls-files', '-s', '.githooks/pre-commit'], cwd=ROOT, capture_output=True, text=True)
    assert listed.stdout.startswith('100755 ')


def test_make_hooks_turns_on_the_committed_hooks(repository):
    assert repository.git('config', '--local', 'core.hooksPath').strip() == '.githooks'


@pytest.mark.parametrize('name', ['src/main.rs', 'src/a.js', 'src/b.cjs', 'src/c.mjs', 'src/with space.js'])
def test_refuses_a_wrongly_formatted_file(repository, name):
    repository.write(name, 'BAD\n')
    repository.git('add', '.')
    result = repository.commit()
    assert result.returncode != 0
    # The path is the one in the repository, not in the scratch copy.
    assert f'\n{name}:1:BAD' in '\n' + result.stdout + result.stderr
    assert 'make fmt' in result.stderr
    assert '--no-verify' in result.stderr


def test_accepts_formatted_code_quietly(repository):
    repository.write('src/main.rs', 'better\n')
    result = repository.commit('-a')
    assert result.returncode == 0, result.stderr
    assert repository.checks() == 1
    assert result.stderr == ''


def test_checks_what_is_staged_not_the_working_tree(repository):
    repository.write('src/main.rs', 'BAD\n')
    repository.git('add', '.')
    repository.write('src/main.rs', 'fixed but not staged\n')
    assert repository.commit().returncode != 0

    repository.git('add', '.')
    repository.write('src/main.rs', 'BAD, for a later commit\n')
    assert repository.commit().returncode == 0
    assert (repository.path / 'src/main.rs').read_text() == 'BAD, for a later commit\n'


def test_skips_a_commit_without_code(repository):
    repository.write('README.md', 'BAD\n')
    repository.git('add', '.')
    assert repository.commit().returncode == 0
    assert repository.checks() == 0


@pytest.mark.parametrize('name', ['biome.json', 'Makefile', 'rust-toolchain.toml'])
def test_checks_when_the_rules_change(repository, name):
    repository.write(name, MAKEFILE + '# changed\n')
    repository.git('add', '.')
    assert repository.commit().returncode == 0
    assert repository.checks() == 1


def test_works_in_a_worktree_and_a_subfolder(repository):
    repository.git('worktree', 'add', '-q', '../other')
    other = repository.path.parent / 'other'
    (other / 'src/main.rs').write_text('BAD\n')
    assert repository.commit('-a', cwd=other / 'src').returncode != 0
    (other / 'src/main.rs').write_text('fine\n')
    assert repository.commit('-a', cwd=other / 'src').returncode == 0


def test_removes_its_scratch_copy(repository):
    for text, accepted in [('BAD\n', False), ('fine\n', True)]:
        repository.write('src/main.rs', text)
        assert (repository.commit('-a').returncode == 0) == accepted
        assert list(repository.scratch.iterdir()) == []
