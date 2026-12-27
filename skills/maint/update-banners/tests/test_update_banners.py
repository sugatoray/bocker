#!/usr/bin/env python3
"""Checks that SKILL.md matches the banner builder it describes.

Run with: python3 tests/test_update_banners.py
It only reads files; nothing is built and nothing touches the network.
"""
import json
import pathlib
import re
import unittest

SKILL = pathlib.Path(__file__).resolve().parent.parent
REPO = SKILL.parents[2]
BANNER = REPO / 'src/packages/bocker/docs/banner'
TEXT = (SKILL / 'SKILL.md').read_text(encoding='utf-8')
BUILDER = (REPO / 'src/packages/bocker/scripts/create-banner.cjs').read_text(encoding='utf-8')


class UpdateBannersTest(unittest.TestCase):
    def test_version_matches_the_changelog(self):
        version = re.search(r'^  version: "(.+)"$', TEXT, re.M).group(1)
        latest = re.search(r'^## \[(.+?)\]', (SKILL / 'CHANGELOG.md').read_text(encoding='utf-8'), re.M).group(1)
        self.assertEqual(version, latest)

    def test_name_matches_the_folder_and_both_links(self):
        self.assertIn(f'\nname: {SKILL.name}\n', TEXT)
        for agent in ('.agents', '.claude'):
            self.assertEqual((REPO / agent / 'skills' / SKILL.name).resolve(), SKILL)

    def test_named_files_exist(self):
        names = ['config.yaml', 'platform-packages.yaml', 'themes.json', 'banner-template.html',
                 'bocker-banner.html', 'banner_2x.png', 'platform-packages']
        for name in names:
            self.assertIn(name, TEXT)
            self.assertTrue((BANNER / name).exists(), name)
        for test in re.findall(r'node --test (\S+)', TEXT):
            self.assertTrue((REPO / test).is_file(), test)

    def test_named_npm_scripts_exist(self):
        scripts = json.loads((REPO / 'package.json').read_text(encoding='utf-8'))['scripts']
        named = set(re.findall(r'npm run ([\w:]+)', TEXT))
        self.assertEqual(named, {'banner:png', 'banner:check'})
        self.assertLessEqual(named, set(scripts))

    def test_messages_come_from_the_builder(self):
        for message in ('text is too wide in', 'did not load', '--png needs Playwright',
                        'platform-packages.yaml has no banner for: ', 'unknown theme: '):
            self.assertIn(message, TEXT)
            self.assertIn(message, BUILDER)

    def test_readme_line_matches_the_packages(self):
        line = re.search(r'!\[NPM_NAME\]\(\S+\)', TEXT).group(0)
        for readme in (REPO / 'src/platform-packages').glob('*/README.md'):
            name = json.loads((readme.parent / 'package.json').read_text(encoding='utf-8'))['name']
            expected = line.replace('NPM_NAME', name).replace('FOLDER', readme.parent.name)
            self.assertEqual(readme.read_text(encoding='utf-8').splitlines()[:3], [expected, '', f'# {name}'])


if __name__ == '__main__':
    unittest.main()
