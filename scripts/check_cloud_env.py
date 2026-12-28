"""Check the recorded cloud environment against the hosts an environment allows.

The record is meta/notes/envs/bocker-cloud-env.yml: every allowed host, by
group, with a description and a justification. The environment itself is
read from a file (or - for stdin) holding either one host per line (blank
lines and # comments ignored) or JSON: an environment as Claude Code's
environment tools report it ({"network": {"allowed_hosts": [...], ...}}) or
{"allowed_hosts": [...]}. With JSON that carries network settings, those are
compared too.

    uv run scripts/check_cloud_env.py [--yaml RECORD] [HOSTS]
    uv run scripts/check_cloud_env.py [--yaml RECORD] --list [--json]

Without HOSTS it checks the record on its own. --list prints the recorded
hosts, one per line or as a JSON array, to build an environment's list.
Exit status: 0 when everything matches, 1 when something differs or the
record is inconsistent, 2 when an input can't be read.
"""
import argparse
import json
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
RECORD = ROOT / 'meta/notes/envs/bocker-cloud-env.yml'
VERSION = 1
# An exact, lowercase DNS name: what an environment's allowlist accepts.
HOST = re.compile(r'(?=.{1,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z0-9-]{2,63}')
# The record's network settings and the names an environment's JSON uses.
NETWORK = {'access': 'type', 'allow_package_managers': 'allow_package_managers', 'allow_mcp_servers': 'allow_mcp_servers'}


class Unreadable(Exception):
    pass


def load_record(path):
    try:
        import yaml
    except ImportError:
        raise Unreadable('reading the record needs PyYAML: run it with "uv run"')
    try:
        record = yaml.safe_load(Path(path).read_text())
    except (OSError, yaml.YAMLError) as error:
        raise Unreadable(f'{path}: {error}')
    if not isinstance(record, dict) or record.get('version') != VERSION:
        raise Unreadable(f'{path}: expected format version {VERSION}, found {record.get("version") if isinstance(record, dict) else None!r}')
    if not isinstance(record.get('groups'), list):
        raise Unreadable(f'{path}: no groups list')
    return record


def recorded_hosts(record):
    return [entry.get('host') for group in record['groups'] for entry in group.get('hosts') or []]


def problems_in(record):
    """Inconsistencies in the record on its own."""
    found = []
    seen = set()
    ids = set()
    for group in record['groups']:
        gid = group.get('id')
        if not gid:
            found.append('a group has no id')
        elif gid in ids:
            found.append(f'group {gid} appears more than once')
        ids.add(gid)
        for field in ('title', 'description'):
            if not group.get(field):
                found.append(f'group {gid} has no {field}')
        for entry in group.get('hosts') or []:
            host = entry.get('host')
            if not isinstance(host, str) or not HOST.fullmatch(host):
                found.append(f'{host!r} in group {gid} is not an exact host name')
                continue
            if host in seen:
                found.append(f'{host} is recorded more than once')
            seen.add(host)
            for field in ('description', 'justification'):
                if not entry.get(field):
                    found.append(f'{host} has no {field}')
    for entry in record.get('excluded') or []:
        host = entry.get('host')
        if host in seen:
            found.append(f'{host} is both allowed and excluded')
        if not entry.get('reason'):
            found.append(f'excluded {host} has no reason')
    return found


def read_environment(path):
    """(allowed hosts, network settings or None) from a host list or JSON."""
    try:
        text = sys.stdin.read() if path == '-' else Path(path).read_text()
    except OSError as error:
        raise Unreadable(str(error))
    if text.lstrip().startswith(('{', '[')):
        try:
            data = json.loads(text)
        except json.JSONDecodeError as error:
            raise Unreadable(f'{path}: {error}')
        network = data.get('network') if isinstance(data, dict) else None
        if isinstance(network, dict) and isinstance(network.get('allowed_hosts'), list):
            return network['allowed_hosts'], network
        if isinstance(data, dict) and isinstance(data.get('allowed_hosts'), list):
            return data['allowed_hosts'], None
        if isinstance(data, list):
            return data, None
        raise Unreadable(f'{path}: no allowed_hosts list in the JSON')
    hosts = [line.split('#', 1)[0].strip() for line in text.splitlines()]
    return [host for host in hosts if host], None


def differences(record, allowed, network):
    found = []
    recorded = recorded_hosts(record)
    allowed_set = set(allowed)
    for host in recorded:
        if host not in allowed_set:
            found.append(f'{host} is recorded but not allowed by the environment')
    recorded_set = set(recorded)
    excluded = {entry.get('host') for entry in record.get('excluded') or []}
    for host in sorted(allowed_set - recorded_set):
        if host in excluded:
            found.append(f'{host} is allowed by the environment but excluded in the record')
        else:
            found.append(f'{host} is allowed by the environment but not recorded')
    if network is not None:
        expected = (record.get('environment') or {}).get('network') or {}
        for name, key in NETWORK.items():
            if name in expected and key in network and expected[name] != network[key]:
                found.append(f'network {name} is {network[key]!r} in the environment but {expected[name]!r} in the record')
    return found


def main(argv=None):
    parser = argparse.ArgumentParser(description='Check the recorded cloud environment against an environment\'s allowed hosts.')
    parser.add_argument('hosts', nargs='?', help='the environment\'s hosts: a file with one per line, its JSON, or - for stdin')
    parser.add_argument('--yaml', default=RECORD, help='the record (default: %(default)s)')
    parser.add_argument('--list', action='store_true', help='print the recorded hosts instead of checking')
    parser.add_argument('--json', action='store_true', help='with --list, print a JSON array')
    args = parser.parse_args(argv)
    try:
        record = load_record(args.yaml)
        if args.list:
            hosts = recorded_hosts(record)
            print(json.dumps(hosts, indent=2) if args.json else '\n'.join(hosts))
            return 0
        found = problems_in(record)
        if args.hosts is None:
            if not found:
                print(f'OK: the record is consistent ({len(recorded_hosts(record))} hosts)')
        else:
            allowed, network = read_environment(args.hosts)
            found += differences(record, allowed, network)
            if not found:
                print(f'OK: {len(set(allowed))} hosts match the record')
    except Unreadable as error:
        print(f'check_cloud_env: {error}', file=sys.stderr)
        return 2
    for problem in found:
        print(problem)
    return 1 if found else 0


if __name__ == '__main__':
    sys.exit(main())
