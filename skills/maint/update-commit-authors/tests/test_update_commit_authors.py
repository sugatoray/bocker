#!/usr/bin/env python3
"""Red/Green tests for scripts/update_commit_authors.py.

Run with: python3 tests/test_update_commit_authors.py
Each test builds a scratch git repository; nothing touches the network.
"""
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent.parent / 'scripts' / 'update_commit_authors.py'
SUGATO = 'Sugato Ray <sugatoray@users.noreply.github.com>'
CLAUDE = 'Claude <noreply@anthropic.com>'
CODEX = 'Codex <noreply@openai.com>'
DEVIN = 'Devin AI <158243242+devin-ai-integration[bot]@users.noreply.github.com>'


def git(repo, *args, env=None, check=True):
    full = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1', **(env or {}))
    out = subprocess.run(['git', '-C', str(repo), *args], capture_output=True, text=True, env=full)
    if check and out.returncode:
        raise AssertionError(out.stderr)
    return out.stdout.strip()


class Repo:
    def __init__(self, root):
        self.root = root
        git(root, 'init', '-q', '-b', 'main')
        git(root, 'config', 'user.name', 'Someone Else')
        git(root, 'config', 'user.email', 'else@example.com')
        git(root, 'config', 'commit.gpgsign', 'false')
        self.count = 0

    def commit(self, message, who='Claude', email='noreply@anthropic.com', when=None):
        self.count += 1
        (self.root / f'file{self.count}.txt').write_text(f'{self.count}\n')
        git(self.root, 'add', '-A')
        stamp = when or f'{1766000000 + self.count * 60} +0000'
        env = {'GIT_AUTHOR_NAME': who, 'GIT_AUTHOR_EMAIL': email, 'GIT_AUTHOR_DATE': stamp,
               'GIT_COMMITTER_NAME': who, 'GIT_COMMITTER_EMAIL': email, 'GIT_COMMITTER_DATE': stamp}
        git(self.root, 'commit', '-q', '-m', message, env=env)
        return git(self.root, 'rev-parse', 'HEAD')

    def log(self, fmt, *rng):
        return git(self.root, 'log', f'--format={fmt}', *rng).split('\n')

    def run(self, *args):
        env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1')
        return subprocess.run([sys.executable, str(SCRIPT), *args], cwd=self.root,
                              capture_output=True, text=True, env=env)


CLAUDE_MESSAGE = ('Add a thing\n\nIt does what it says.\n\n'
                  'Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\n'
                  'Claude-Session: https://claude.ai/code/session_123\n')


class UpdateCommitAuthors(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Repo(pathlib.Path(self.tmp.name))
        self.base = self.repo.commit('Base', who='Sugato Ray', email='sugatoray@users.noreply.github.com')

    def tearDown(self):
        self.tmp.cleanup()

    def apply(self, *args):
        result = self.repo.run(self.base, '--apply', *args)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result

    def test_rewrites_author_committer_and_trailers(self):
        self.repo.commit(CLAUDE_MESSAGE)
        self.repo.commit('Fix it\n\nCo-authored-by: Claude <noreply@anthropic.com>\n')
        self.apply()
        rng = f'{self.base}..main'
        self.assertEqual(self.repo.log('%an <%ae>|%cn <%ce>', rng), [f'{SUGATO}|{SUGATO}'] * 2)
        bodies = git(self.repo.root, 'log', '--format=%B%x00', rng).split('\x00')
        self.assertEqual(bodies[1].strip('\n'), 'Add a thing\n\nIt does what it says.\n\n'
                         f'Co-authored-by: {SUGATO}\nCo-authored-by: {CLAUDE}')
        self.assertEqual(bodies[0].strip('\n'), f'Fix it\n\nCo-authored-by: {SUGATO}\nCo-authored-by: {CLAUDE}')

    def test_keeps_trees_dates_and_subjects(self):
        self.repo.commit(CLAUDE_MESSAGE)
        self.repo.commit('Second\n')
        rng = f'{self.base}..main'
        before = self.repo.log('%T %ad %cd %s', rng)
        self.apply()
        self.assertEqual(self.repo.log('%T %ad %cd %s', rng), before)

    def test_keeps_exact_timestamps_and_timezones(self):
        self.repo.commit(CLAUDE_MESSAGE, when='1766000123 +0530')
        stamp = '1766999999 -0800'
        git(self.repo.root, 'commit', '-q', '--amend', '--no-edit',
            env={'GIT_COMMITTER_DATE': stamp, 'GIT_COMMITTER_NAME': 'Claude', 'GIT_COMMITTER_EMAIL': 'noreply@anthropic.com'})
        fmt = '%ad|%cd'
        before = self.repo.log(fmt, '--date=raw', '-1', 'main')
        self.assertEqual(before, ['1766000123 +0530|1766999999 -0800'])
        self.apply()
        self.assertEqual(self.repo.log(fmt, '--date=raw', '-1', 'main'), before)
        self.assertEqual(self.repo.log('%an', '-1', 'main'), ['Sugato Ray'])

    def test_dry_run_changes_nothing(self):
        head = self.repo.commit(CLAUDE_MESSAGE)
        result = self.repo.run(self.base)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('would rewrite 1', result.stdout)
        self.assertIn('Add a thing', result.stdout)
        self.assertEqual(git(self.repo.root, 'rev-parse', 'main'), head)

    def test_second_run_is_a_no_op(self):
        self.repo.commit(CLAUDE_MESSAGE)
        self.apply()
        head = git(self.repo.root, 'rev-parse', 'main')
        result = self.apply()
        self.assertIn('nothing to rewrite', result.stdout)
        self.assertEqual(git(self.repo.root, 'rev-parse', 'main'), head)

    def test_commits_already_right_keep_their_hash(self):
        right = self.repo.commit(f'Right\n\nCo-authored-by: {SUGATO}\nCo-authored-by: {CLAUDE}\n',
                                 who='Sugato Ray', email='sugatoray@users.noreply.github.com')
        self.repo.commit(CLAUDE_MESSAGE)
        self.apply()
        self.assertEqual(self.repo.log('%H', f'{self.base}..main')[-1], right)

    def test_agent_presets_and_custom_people(self):
        self.repo.commit('One\n')
        self.apply('--agent', 'codex')
        self.assertEqual(self.repo.log('%(trailers:key=Co-authored-by,valueonly,separator=%x2C)', '-1', 'main'),
                         [f'{SUGATO},{CODEX}'])
        self.apply('--agent', 'devin')
        self.assertEqual(self.repo.log('%(trailers:key=Co-authored-by,valueonly,separator=%x2C)', '-1', 'main'),
                         [f'{SUGATO},{DEVIN}'])
        self.apply('--author', 'A B <a@b.c>', '--co-author', 'A B <a@b.c>', '--co-author', 'X <x@y.z>')
        self.assertEqual(self.repo.log('%an <%ae>|%(trailers:key=Co-authored-by,valueonly,separator=%x2C)', '-1', 'main'),
                         ['A B <a@b.c>|A B <a@b.c>,X <x@y.z>'])

    def test_keeps_other_trailers_in_the_same_block(self):
        self.repo.commit('Change\n\nSigned-off-by: Someone <s@e.x>\nCo-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>\n')
        self.apply()
        body = git(self.repo.root, 'log', '-1', '--format=%B', 'main')
        self.assertEqual(body, f'Change\n\nSigned-off-by: Someone <s@e.x>\nCo-authored-by: {SUGATO}\nCo-authored-by: {CLAUDE}')

    def test_subject_only_message(self):
        self.repo.commit('Only a subject')
        self.apply()
        self.assertEqual(git(self.repo.root, 'log', '-1', '--format=%B', 'main'),
                         f'Only a subject\n\nCo-authored-by: {SUGATO}\nCo-authored-by: {CLAUDE}')

    def test_merge_commits_keep_their_shape(self):
        git(self.repo.root, 'checkout', '-q', '-b', 'side')
        self.repo.commit('Side work\n')
        git(self.repo.root, 'checkout', '-q', 'main')
        self.repo.commit('Main work\n')
        env = {'GIT_AUTHOR_DATE': '1766100000 +0000', 'GIT_COMMITTER_DATE': '1766100000 +0000'}
        git(self.repo.root, 'merge', '-q', '--no-ff', '-m', 'Merge side', 'side', env=env)
        before = self.repo.log('%T %s', f'{self.base}..main')
        self.apply()
        self.assertEqual(self.repo.log('%T %s', f'{self.base}..main'), before)
        parents = git(self.repo.root, 'log', '-1', '--format=%P', 'main').split()
        self.assertEqual(len(parents), 2)
        for parent in parents:
            self.assertEqual(git(self.repo.root, 'log', '-1', '--format=%an', parent), 'Sugato Ray')

    def test_backup_ref_and_undo_hint(self):
        old = self.repo.commit(CLAUDE_MESSAGE)
        result = self.apply()
        self.assertEqual(git(self.repo.root, 'rev-parse', 'refs/update-commit-authors/backup/main'), old)
        self.assertIn(f'git update-ref refs/heads/main {old}', result.stdout)

    def test_refuses_commits_on_the_upstream(self):
        self.repo.commit(CLAUDE_MESSAGE)
        remote = pathlib.Path(self.tmp.name) / 'remote.git'
        subprocess.run(['git', 'init', '-q', '--bare', str(remote)], check=True)
        git(self.repo.root, 'remote', 'add', 'origin', str(remote))
        git(self.repo.root, 'push', '-q', '-u', 'origin', 'main')
        head = git(self.repo.root, 'rev-parse', 'main')
        result = self.repo.run(self.base, '--apply')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('already on origin/main', result.stderr)
        self.assertEqual(git(self.repo.root, 'rev-parse', 'main'), head)
        self.apply('--allow-pushed')
        self.assertNotEqual(git(self.repo.root, 'rev-parse', 'main'), head)

    def test_refuses_a_base_that_is_not_an_ancestor(self):
        git(self.repo.root, 'checkout', '-q', '-b', 'other')
        other = self.repo.commit('Elsewhere\n')
        git(self.repo.root, 'checkout', '-q', 'main')
        self.repo.commit(CLAUDE_MESSAGE)
        result = self.repo.run(other, '--apply')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('is not an ancestor', result.stderr)

    def test_rewrites_another_branch_without_checking_it_out(self):
        git(self.repo.root, 'branch', 'work')
        git(self.repo.root, 'checkout', '-q', 'work')
        self.repo.commit(CLAUDE_MESSAGE)
        git(self.repo.root, 'checkout', '-q', 'main')
        self.apply('--branch', 'work')
        self.assertEqual(self.repo.log('%an', f'{self.base}..work'), ['Sugato Ray'])


if __name__ == '__main__':
    unittest.main()
