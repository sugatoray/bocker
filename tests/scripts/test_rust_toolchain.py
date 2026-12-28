"""Check that rust-toolchain.toml alone chooses the Rust that builds Bocker."""

from pathlib import Path
import re
import tomllib

import yaml

ROOT = Path(__file__).resolve().parents[2]
PACKAGE = ROOT / 'src/packages/bocker'
TOOLCHAIN = tomllib.loads((ROOT / 'rust-toolchain.toml').read_text())['toolchain']
WORKFLOWS = sorted((ROOT / '.github/workflows').glob('*.yml'))


def numbers(version):
    return tuple(map(int, version.split('.')))


def test_pins_an_exact_version_that_is_new_enough():
    # "stable", or "1.101" without a patch number, would move by itself.
    assert re.fullmatch(r'\d+\.\d+\.\d+', TOOLCHAIN['channel'])
    declared = tomllib.loads((PACKAGE / 'Cargo.toml').read_text())['package']['rust-version']
    assert numbers(TOOLCHAIN['channel']) >= numbers(declared)


def test_installs_what_make_lint_needs():
    assert TOOLCHAIN['profile'] == 'minimal'
    assert set(TOOLCHAIN['components']) == {'clippy', 'rustfmt'}


def test_the_file_explains_every_key():
    text = (ROOT / 'rust-toolchain.toml').read_text()
    for key in ['channel', 'components', 'targets', 'profile', 'path']:
        assert re.search(rf'^# {key}: ', text, re.M), key


def test_nothing_else_names_a_toolchain():
    files = [*WORKFLOWS, ROOT / 'Makefile', *(ROOT / 'scripts').glob('*.*'), *(PACKAGE / 'scripts').glob('*.*')]
    named = re.compile(r'\+stable|rustup default|rustup (toolchain )?(install|update) +[^\s#]|--toolchain +(stable|\d)|RUSTUP_TOOLCHAIN')
    assert [(f.name, line) for f in files for line in f.read_text().splitlines() if named.search(line)] == []


def test_workflows_install_it_before_its_targets():
    found = 0
    for file in WORKFLOWS:
        for job in yaml.safe_load(file.read_text())['jobs'].values():
            runs = '\n'.join(step.get('run', '') for step in job['steps'])
            if re.search(r'rustup|cargo (test|build)|make (tools|clippy|test-rust)|build-(linux|desktop)\.sh', runs):
                found += 1
                assert re.search(r'^rustup toolchain install( #.*)?$', runs, re.M), (file.name, runs)
                if 'rustup target add' in runs:
                    assert runs.index('rustup toolchain install') < runs.index('rustup target add')
            if 'build-linux.sh' in runs:
                assert re.search(r'rustup target add .*x86_64-unknown-linux-musl .*aarch64-unknown-linux-musl', runs), file.name
    assert found >= 9
