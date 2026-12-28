"""Check that the offline dashboard reflects the Bocker documentation."""
import importlib.util
import json
from pathlib import Path
import re
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
PAGE = (ROOT / 'docs/feature-dashboard.html').read_text()

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location('refresh', ROOT / 'scripts/refresh_dashboard.py')
dashboard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(dashboard)


def lines(text):
    return [line for line in text.splitlines() if line.strip()]


def render(markdown):
    """Run the page's own Markdown renderer."""
    code = PAGE.split('// Markdown start\n')[1].split('// Markdown end')[0]
    script = code + 'process.stdout.write(markdown(JSON.parse(process.argv[1])))'
    return subprocess.run(['node', '-e', script, json.dumps(markdown)], capture_output=True, text=True, check=True).stdout


class DashboardTest(unittest.TestCase):
    def test_snapshot(self):
        data = json.loads(PAGE.split('<script type="application/json" id="snapshot">')[1].split('</script>')[0])
        plan = (ROOT / 'docs/.scrolls/PLAN.md').read_text()
        self.assertEqual([(x['status'], x['detail']) for x in data['items']],
                         [(dashboard.STATUS[mark], text) for mark, text in re.findall(r'^- \[(.)\] (.+)', plan, re.M)])
        inventory = (ROOT / 'meta/FEATURES.md').read_text()
        shown = []
        for area, entries in data['features'].items():
            shown.append('## ' + area)
            for entry in entries:
                shown += ['### ' + entry['title'], *lines(entry['detail'])]
        # Every line of the inventory is in the page, nested bullets and tables too.
        self.assertEqual(shown, lines(inventory[inventory.index('\n## '):]))
        gaps = (ROOT / 'docs/.scrolls/GAP_ANALYSIS.md').read_text()
        self.assertEqual(data['limits'], re.findall(r'^- (.+)', gaps, re.M))
        self.assertNotRegex(PAGE, r'<(?:script|img|link) [^>]*(?:src|href)="https?:')


class ChecklistTest(unittest.TestCase):
    def test_marks_give_four_statuses(self):
        text = '## Area\n\n- [x] Built.\n- [u] Needs a `last` check.\n- [~] Half built.\n- [ ] Later.\n'
        self.assertEqual(dashboard.checklist(text, {'Later.': ('Other', 'Short')}), [
            {'area': 'Area', 'title': 'Built.', 'status': 'Implemented', 'detail': 'Built.'},
            {'area': 'Area', 'title': 'Needs a last check.', 'status': 'UAT pending', 'detail': 'Needs a `last` check.'},
            {'area': 'Area', 'title': 'Half built.', 'status': 'WIP', 'detail': 'Half built.'},
            {'area': 'Other', 'title': 'Short', 'status': 'Remaining', 'detail': 'Later.'}])

    def test_an_unknown_mark_is_an_error(self):
        with self.assertRaises(ValueError):
            dashboard.checklist('- [X] Built.', {})

    def test_the_page_knows_every_status(self):
        script = PAGE.split("<script>\n'use strict';")[1]
        for status in dashboard.STATUS.values():
            self.assertIn("'" + status + "'", script)


class InventoryTest(unittest.TestCase):
    def test_a_feature_keeps_its_nested_text(self):
        text = '# Title\n\nIntro.\n\n## Area\n\n### One\n\nText.\n\n- a\n  - b\n\n| x |\n| --- |\n\n### Two\n\n1. c\n'
        self.assertEqual(dashboard.inventory(text), {'Area': [
            {'title': 'One', 'detail': 'Text.\n\n- a\n  - b\n\n| x |\n| --- |'},
            {'title': 'Two', 'detail': '1. c'}]})

    def test_text_that_the_page_would_drop_is_an_error(self):
        for text in ('## Area\n\n- No heading.\n', '## Area\n\n### Empty\n\n### Two\n\nText.\n'):
            with self.assertRaises(ValueError):
                dashboard.inventory(text)


class MarkdownTest(unittest.TestCase):
    def test_nested_lists(self):
        self.assertEqual(render('- a\n  - b\n  - c\n- d'),
                         '<ul><li>a<ul><li>b</li><li>c</li></ul></li><li>d</li></ul>')
        self.assertEqual(render('1. a\n   - b\n2. c'),
                         '<ol><li>a<ul><li>b</li></ul></li><li>c</li></ol>')

    def test_paragraph_table_and_inline(self):
        self.assertEqual(render('**Bold:** `a<b` and [text](x.md).\n\n| H | I |\n| --- | --- |\n| `a\\|b` | c |'),
                         '<p><strong>Bold:</strong> <code>a&lt;b</code> and text.</p>'
                         '<table><tr><th>H</th><th>I</th></tr><tr><td><code>a|b</code></td><td>c</td></tr></table>')

    def test_code_is_not_formatted(self):
        self.assertEqual(render('`[a](b) **c**`'), '<p><code>[a](b) **c**</code></p>')


if __name__ == '__main__':
    unittest.main()
