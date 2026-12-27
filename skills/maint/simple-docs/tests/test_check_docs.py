#!/usr/bin/env python3
"""Red/Green tests for scripts/check_docs.py.

Run with: python3 tests/test_check_docs.py
Each test writes its own files in a scratch directory; nothing touches the network.
"""
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

SKILL = pathlib.Path(__file__).resolve().parent.parent
SCRIPT = SKILL / 'scripts' / 'check_docs.py'
LONG = 'This sentence has ' + 'many ' * 25 + 'words.'


class CheckDocsTest(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = pathlib.Path(scratch.name)

    def git(self, *args):
        env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM='1')
        subprocess.run(['git', '-c', 'user.name=T', '-c', 'user.email=t@example.com', *args],
                       cwd=self.root, env=env, check=True, capture_output=True)

    def write(self, text, name='doc.md'):
        (self.root / name).write_text(text, encoding='utf-8')

    def commit(self, text, name='doc.md'):
        if not (self.root / '.git').exists():
            self.git('init', '-q')
        self.write(text, name)
        self.git('add', '-A')
        self.git('commit', '-qm', 'x')

    def check(self, *args):
        return subprocess.run([sys.executable, str(SCRIPT), *(args or ['doc.md'])],
                              cwd=self.root, capture_output=True, text=True)

    def test_short_sentences_pass(self):
        self.write('# Title\n\nRun the tests. Commit the result.\n\n- Use bullets.\n')
        out = self.check()
        self.assertEqual(out.returncode, 0, out.stdout + out.stderr)
        self.assertIn('doc.md: 100% (3 of 3 sentences are short)', out.stdout)

    def test_long_sentence_is_reported_with_its_line(self):
        self.write(f'# Title\n\nShort one.\n\n{LONG}\n')
        out = self.check()
        self.assertEqual(out.returncode, 1)
        self.assertIn('doc.md:5: sentence has 29 words', out.stdout)
        self.assertIn('doc.md: 50% (1 of 2 sentences are short)', out.stdout)

    def test_a_few_long_sentences_are_allowed(self):
        self.write('- Short one.\n' * 9 + f'- {LONG}\n')
        self.assertEqual(self.check().returncode, 0)
        self.assertEqual(self.check('doc.md', '--min', '95').returncode, 1)

    def test_long_blocks_fail_whatever_the_score(self):
        self.write('One two. ' * 7 + '\n')
        out = self.check()
        self.assertEqual(out.returncode, 1)
        self.assertIn('doc.md:1: paragraph has 7 sentences', out.stdout)
        self.write('- One two. Three four.\n- ' + 'One two. ' * 5 + '\n')
        out = self.check()
        self.assertEqual(out.returncode, 1)
        self.assertIn('doc.md:2: list item has 5 sentences', out.stdout)

    def test_code_tables_and_links_do_not_count_as_words(self):
        long_code = 'a ' * 40
        self.write(f'Run `{long_code}` now.\n\n```sh\n{long_code}\n```\n\n| {long_code} |\n| --- |\n\n'
                   f'See [the guide](https://example.com/{"x/" * 40}).\n')
        out = self.check()
        self.assertEqual(out.returncode, 0, out.stdout)
        self.assertIn('2 of 2', out.stdout)

    def test_abbreviations_and_versions_do_not_end_a_sentence(self):
        self.write('Use version 1.2 of x, e.g. The one in v1.2.3 here.\n')
        self.assertIn('1 of 1', self.check().stdout)

    def test_against_lists_lost_facts(self):
        self.commit('# Title\n\n## Old part\n\nRun `make lint` on [the page](a.md) within 14 days.\n\n```sh\nnpm ci\n```\n')
        self.write('# Title\n\nRun the linter.\n')
        out = self.check('doc.md', '--against', 'HEAD')
        self.assertEqual(out.returncode, 1)
        for fact in ('code: make lint', 'link: a.md', 'number: 14', 'heading: old-part', 'code: npm ci'):
            self.assertIn(f'lost {fact}', out.stdout)

    def test_against_accepts_a_faithful_rewrite(self):
        self.commit('# Title\n\nRun `make lint`, which takes 14 minutes, and read [the page](a.md).\n')
        self.write('# Title\n\n1. Run `make lint`. It takes 14 minutes.\n2. Read [this page](a.md).\n')
        out = self.check('doc.md', '--against', 'HEAD')
        self.assertEqual(out.returncode, 0, out.stdout)
        self.assertIn('no facts lost since HEAD', out.stdout)

    def test_list_numbering_is_not_a_fact(self):
        self.commit('7. Run `a`.\n')
        self.write('- Run `a`.\n')
        self.assertEqual(self.check('doc.md', '--against', 'HEAD').returncode, 0)

    def test_facts_may_move_between_the_given_files(self):
        self.commit('Run `make lint`.\n')
        self.write('Read the other file.\n')
        self.write('Run `make lint`.\n', 'other.md')
        self.assertEqual(self.check('doc.md', '--against', 'HEAD').returncode, 1)
        self.assertEqual(self.check('doc.md', 'other.md', '--against', 'HEAD').returncode, 0)

    def test_bad_input_exits_2(self):
        self.assertEqual(self.check('missing.md').returncode, 2)
        self.commit('Text.\n')
        out = self.check('doc.md', '--against', 'nope')
        self.assertEqual(out.returncode, 2)
        self.assertIn('nope', out.stderr)


class SkillTest(unittest.TestCase):
    def test_version_name_and_links(self):
        text = (SKILL / 'SKILL.md').read_text(encoding='utf-8')
        version = re.search(r'^  version: "(.+)"$', text, re.M).group(1)
        self.assertIn(f'## [{version}]', (SKILL / 'CHANGELOG.md').read_text(encoding='utf-8'))
        self.assertIn(f'\nname: {SKILL.name}\n', text)
        for agent in ('.agents', '.claude'):
            self.assertEqual((SKILL.parents[2] / agent / 'skills' / SKILL.name).resolve(), SKILL)


if __name__ == '__main__':
    unittest.main()
