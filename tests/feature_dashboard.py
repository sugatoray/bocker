"""Check that the offline dashboard reflects the experiment documents."""
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]


class DashboardTest(unittest.TestCase):
    def test_snapshot(self):
        page = (ROOT / 'docs/feature-dashboard.html').read_text()
        data = json.loads(page.split('<script type="application/json" id="snapshot">')[1].split('</script>')[0])
        plan = (ROOT / 'docs/.scrolls/PLAN.md').read_text()
        self.assertEqual([(x['done'], x['detail']) for x in data['items']],
                         [(mark == 'x', text) for mark, text in re.findall(r'^- \[([x ])\] (.+)', plan, re.M)])
        inventory = (ROOT / 'meta/FEATURES.md').read_text()
        self.assertEqual([entry for group in data['features'].values() for entry in group],
                         re.findall(r'^- (.+)', inventory, re.M))
        gaps = (ROOT / 'docs/.scrolls/GAP_ANALYSIS.md').read_text()
        self.assertEqual(data['limits'], re.findall(r'^- (.+)', gaps, re.M))
        self.assertNotRegex(page, r'<(?:script|img|link) [^>]*(?:src|href)="https?:')


if __name__ == '__main__':
    unittest.main()
