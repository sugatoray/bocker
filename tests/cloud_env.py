"""Check scripts/check_cloud_env.py, which compares the recorded cloud
environment (meta/notes/envs/bocker-cloud-env.yml) with the hosts an
environment actually allows."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / 'scripts/check_cloud_env.py'
RECORD = ROOT / 'meta/notes/envs/bocker-cloud-env.yml'

GOOD = """\
version: 1
environment:
  name: sample
  network:
    access: limited
    allow_package_managers: true
    allow_mcp_servers: false
groups:
  - id: one
    title: One
    description: The first group.
    hosts:
      - host: a.example.com
        description: A.
        justification: Needed for A.
      - host: b.example.com
        description: B.
        justification: Needed for B.
  - id: two
    title: Two
    description: The second group.
    hosts:
      - host: c.example.org
        description: C.
        justification: Needed for C.
excluded:
  - host: "*.example.net"
    reason: Wildcards aren't accepted.
  - host: old.example.com
    reason: Retired.
"""


class CheckCloudEnv(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.dir = Path(self.temp.name)

    def tearDown(self):
        self.temp.cleanup()

    def write(self, name, text):
        path = self.dir / name
        path.write_text(textwrap.dedent(text))
        return path

    def run_script(self, *args, stdin=None):
        return subprocess.run([sys.executable, '-I', str(SCRIPT), *map(str, args)],
                              input=stdin, capture_output=True, text=True, timeout=60)

    def check(self, actual, record=GOOD, suffix='.txt'):
        yml = self.write('env.yml', record)
        hosts = self.write('actual' + suffix, actual)
        return self.run_script('--yaml', yml, hosts)

    # Comparing with an environment's host list.

    def test_a_matching_plain_list_passes(self):
        result = self.check('c.example.org\n# a comment\n\nb.example.com\na.example.com\n')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('3 hosts match', result.stdout)

    def test_hosts_missing_from_the_environment_are_reported(self):
        result = self.check('a.example.com\nc.example.org\n')
        self.assertEqual(result.returncode, 1)
        self.assertIn('b.example.com', result.stdout)
        self.assertIn('not allowed by the environment', result.stdout)

    def test_hosts_the_file_does_not_record_are_reported(self):
        result = self.check('a.example.com\nb.example.com\nc.example.org\nnew.example.com\n')
        self.assertEqual(result.returncode, 1)
        self.assertIn('new.example.com', result.stdout)
        self.assertIn('not recorded', result.stdout)

    def test_an_excluded_host_in_the_environment_is_reported(self):
        result = self.check('a.example.com\nb.example.com\nc.example.org\nold.example.com\n')
        self.assertEqual(result.returncode, 1)
        self.assertIn('old.example.com', result.stdout)
        self.assertIn('excluded', result.stdout)

    def test_environment_json_is_read_with_its_network_settings(self):
        hosts = ['a.example.com', 'b.example.com', 'c.example.org']
        network = {'type': 'limited', 'allow_package_managers': True, 'allow_mcp_servers': False, 'allowed_hosts': hosts}
        result = self.check(json.dumps({'name': 'sample', 'network': network}), suffix='.json')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_bare_allowed_hosts_json_object_is_read(self):
        result = self.check(json.dumps({'allowed_hosts': ['a.example.com', 'b.example.com', 'c.example.org']}), suffix='.json')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_differing_network_settings_are_reported(self):
        network = {'type': 'limited', 'allow_package_managers': False, 'allow_mcp_servers': False,
                   'allowed_hosts': ['a.example.com', 'b.example.com', 'c.example.org']}
        result = self.check(json.dumps({'network': network}), suffix='.json')
        self.assertEqual(result.returncode, 1)
        self.assertIn('allow_package_managers', result.stdout)

    def test_the_host_list_can_come_from_stdin(self):
        yml = self.write('env.yml', GOOD)
        result = self.run_script('--yaml', yml, '-', stdin='a.example.com\nb.example.com\nc.example.org\n')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    # Checking the file on its own.

    def test_the_file_alone_is_checked_without_a_host_list(self):
        result = self.run_script('--yaml', self.write('env.yml', GOOD))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('3 hosts', result.stdout)

    def test_a_duplicate_host_is_reported(self):
        record = GOOD.replace('host: c.example.org', 'host: a.example.com')
        result = self.run_script('--yaml', self.write('env.yml', record))
        self.assertEqual(result.returncode, 1)
        self.assertIn('a.example.com', result.stdout)
        self.assertIn('more than once', result.stdout)

    def test_a_wildcard_or_malformed_host_is_reported(self):
        for bad in ('"*.example.com"', 'Upper.Example.com', 'https://a.example.com', 'a.example.com:443'):
            with self.subTest(bad=bad):
                record = GOOD.replace('host: b.example.com', f'host: {bad}')
                result = self.run_script('--yaml', self.write('env.yml', record))
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn('not an exact host name', result.stdout)

    def test_a_host_without_a_description_or_justification_is_reported(self):
        for field in ('description', 'justification'):
            with self.subTest(field=field):
                record = GOOD.replace(f'        {field}: Needed for B.\n' if field == 'justification' else '        description: B.\n', '')
                result = self.run_script('--yaml', self.write('env.yml', record))
                self.assertEqual(result.returncode, 1, result.stdout)
                self.assertIn('b.example.com', result.stdout)
                self.assertIn(field, result.stdout)

    def test_an_excluded_host_listed_in_a_group_is_reported(self):
        record = GOOD.replace('host: old.example.com', 'host: c.example.org')
        result = self.run_script('--yaml', self.write('env.yml', record))
        self.assertEqual(result.returncode, 1)
        self.assertIn('c.example.org', result.stdout)
        self.assertIn('excluded', result.stdout)

    def test_an_unknown_format_version_is_refused(self):
        result = self.run_script('--yaml', self.write('env.yml', GOOD.replace('version: 1', 'version: 2')))
        self.assertEqual(result.returncode, 2)
        self.assertIn('version', result.stderr)

    def test_an_unreadable_host_list_is_refused(self):
        yml = self.write('env.yml', GOOD)
        result = self.run_script('--yaml', yml, self.write('actual.json', '{"no": "hosts"}'))
        self.assertEqual(result.returncode, 2)
        self.assertIn('allowed_hosts', result.stderr)

    # Producing the list.

    def test_list_prints_every_host_in_file_order(self):
        result = self.run_script('--yaml', self.write('env.yml', GOOD), '--list')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.split(), ['a.example.com', 'b.example.com', 'c.example.org'])

    def test_list_json_prints_a_json_array(self):
        result = self.run_script('--yaml', self.write('env.yml', GOOD), '--list', '--json')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), ['a.example.com', 'b.example.com', 'c.example.org'])

    # The committed record.

    def test_the_committed_record_is_consistent(self):
        result = self.run_script('--yaml', RECORD)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_the_default_record_is_the_committed_one(self):
        default = self.run_script('--list')
        explicit = self.run_script('--yaml', RECORD, '--list')
        self.assertEqual(default.returncode, 0, default.stderr)
        self.assertEqual(default.stdout, explicit.stdout)


if __name__ == '__main__':
    unittest.main()
