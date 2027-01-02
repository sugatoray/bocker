"""Check that an npm publish refuses a VM image release run from a commit
whose VM image would be different, and accepts one whose image is the same.
"""

import os
from pathlib import Path
import re
import shutil
import subprocess

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/check_vm_inputs.sh'
WORKFLOW = ROOT / '.github/workflows/bocker-npm-publish.yml'
PACKAGE = 'src/packages/bocker'

IN_THE_IMAGE = [
    f'{PACKAGE}/src/main.rs',
    f'{PACKAGE}/src/containers/execution.rs',
    f'{PACKAGE}/Cargo.toml',
    f'{PACKAGE}/Cargo.lock',
    f'{PACKAGE}/build.rs',
    f'{PACKAGE}/guest/init',
    f'{PACKAGE}/guest/alpine-x86_64.lock',
    f'{PACKAGE}/scripts/build-linux.sh',
    f'{PACKAGE}/scripts/build-guest.sh',
    f'{PACKAGE}/scripts/fetch-buildkit.sh',
    f'{PACKAGE}/scripts/buildkit.pins',
    f'{PACKAGE}/scripts/youki-build.sh',
    f'{PACKAGE}/scripts/youki-rootless.patch',
    f'{PACKAGE}/scripts/youki-new.patch',
    f'{PACKAGE}/scripts/licenses.py',
    f'{PACKAGE}/scripts/guest-archive.py',
    f'{PACKAGE}/scripts/guest-release.py',
    f'{PACKAGE}/scripts/stage-vm-package.cjs',
    # Its VM image section goes into each VM package.
    f'{PACKAGE}/THIRD_PARTY.md',
    f'{PACKAGE}/scripts/platform-packages.cjs',
    f'{PACKAGE}/bin/platform.cjs',
    # Bocker is compiled with it.
    f'{PACKAGE}/docs/cli-tour/cli-tour.html',
    'src/platform-packages/bocker-vm-win32-x64/package.json',
    # The versions of Rust, and of Zig and cargo-zigbuild.
    'rust-toolchain.toml',
    'uv.lock',
]
NOT_IN_THE_IMAGE = [
    'README.md',
    'pyproject.toml',
    '.github/workflows/bocker-npm-publish.yml',
    'tests/packages/bocker/lifecycle.rs',
    'src/platform-packages/bocker-vm-win32-x64/README.md',
    'src/platform-packages/bocker-vm-win32-x64/CHANGELOG.md',
    'src/platform-packages/bocker-linux-x64/package.json',
    f'{PACKAGE}/README.md',
    f'{PACKAGE}/CHANGELOG.md',
    # Its version is checked against the run's pins.env.
    f'{PACKAGE}/package.json',
    f'{PACKAGE}/bin/bocker.cjs',
    f'{PACKAGE}/docs/banner/README.md',
    f'{PACKAGE}/scripts/publish-npm.cjs',
    f'{PACKAGE}/scripts/build-desktop.sh',
    f'{PACKAGE}/scripts/vfkit.pins',
]
# The files of the package that never reach the VM image. A new file must be
# added here, or to the list in the script.
OUTSIDE = {
    '.gitignore', 'CHANGELOG.md', 'LICENSE', 'README.md', 'SECURITY.md', 'bin/bocker.cjs', 'deny.toml', 'docs', 'package.json',
    'scripts/boot-guest-qemu.sh', 'scripts/build-desktop.sh', 'scripts/bump-version.cjs', 'scripts/check-package.cjs',
    'scripts/check-help.cjs', 'scripts/create-banner.cjs', 'scripts/create-cli-tour.cjs', 'scripts/create-mockup.cjs', 'scripts/theme-docs.cjs', 'scripts/fetch-vfkit.sh', 'scripts/publish-npm.cjs',
    'scripts/release-notes.cjs', 'scripts/stage-buildkit-package.cjs', 'scripts/stage-platform-package.cjs', 'scripts/sync-platform-packages.cjs',
    'scripts/vfkit.pins', 'scripts/build-qemu-windows.sh', 'scripts/planned-packages.cjs', 'scripts/qemu-devices.mak',
    'scripts/qemu.pins',
}  # fmt: skip


def git(repo, *args):
    env = {**os.environ, 'GIT_CONFIG_GLOBAL': os.devnull, 'GIT_CONFIG_SYSTEM': os.devnull}
    identity = ['-c', 'user.name=t', '-c', 'user.email=t@example.com']
    return subprocess.run(['git', *identity, *args], cwd=repo, env=env, check=True, capture_output=True, text=True).stdout


def commit(repo, files):
    for name, text in files.items():
        file = repo / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)
    git(repo, 'add', '-A')
    git(repo, 'commit', '-q', '-m', 'change')
    return git(repo, 'rev-parse', 'HEAD').strip()


@pytest.fixture
def origin(tmp_path):
    repo = tmp_path / 'origin'
    repo.mkdir()
    git(repo, 'init', '-q', '-b', 'master')
    git(repo, 'config', 'uploadpack.allowAnySHA1InWant', 'true')  # as GitHub does
    (repo / 'scripts').mkdir()
    shutil.copy(SCRIPT, repo / 'scripts')
    commit(repo, {name: 'old\n' for name in IN_THE_IMAGE + NOT_IN_THE_IMAGE if 'youki-new' not in name})
    return repo


def check(repo, revision):
    command = ['sh', 'scripts/check_vm_inputs.sh', revision]
    return subprocess.run(command, cwd=repo, capture_output=True, text=True)


@pytest.mark.parametrize('name', IN_THE_IMAGE)
def test_refuses_a_run_from_before_a_change_to_the_image(origin, name):
    run = git(origin, 'rev-parse', 'HEAD').strip()
    commit(origin, {name: 'new\n'})
    result = check(origin, run)
    assert result.returncode == 1
    assert name in result.stderr
    assert 'Run Bocker VM image release again' in result.stderr


def test_refuses_a_run_from_before_a_file_was_removed(origin):
    run = git(origin, 'rev-parse', 'HEAD').strip()
    git(origin, 'rm', '-q', f'{PACKAGE}/scripts/youki-rootless.patch')
    commit(origin, {})
    assert check(origin, run).returncode == 1


def test_accepts_other_changes(origin):
    run = git(origin, 'rev-parse', 'HEAD').strip()
    commit(origin, dict.fromkeys(NOT_IN_THE_IMAGE, 'new\n'))
    result = check(origin, run)
    assert result.returncode == 0, result.stderr


def test_accepts_the_same_commit(origin):
    assert check(origin, git(origin, 'rev-parse', 'HEAD').strip()).returncode == 0


@pytest.mark.parametrize('name, accepted', [(f'{PACKAGE}/src/main.rs', False), (f'{PACKAGE}/README.md', True)])
def test_fetches_the_commit_of_the_run_into_a_shallow_checkout(origin, tmp_path, name, accepted):
    run = git(origin, 'rev-parse', 'HEAD').strip()
    commit(origin, {name: 'new\n'})
    git(tmp_path, 'clone', '-q', '--depth=1', f'file://{origin}', 'checkout')
    result = check(tmp_path / 'checkout', run)
    assert result.returncode == (0 if accepted else 1), result.stderr
    assert (name in result.stderr) != accepted


@pytest.mark.parametrize('revision', ['f' * 40, 'null', '', '--output=x'])
def test_fails_without_the_commit_of_the_run(origin, revision):
    git(origin, 'remote', 'add', 'origin', str(origin))
    result = check(origin, revision)
    assert result.returncode != 0
    assert result.stderr


def files_in_the_image():
    listed = subprocess.run(['sh', str(SCRIPT), '--list'], cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return {name.removeprefix(f'{PACKAGE}/') for name in listed.split()}


def test_everything_that_packs_the_vm_packages_is_in_the_list():
    """Follow what stage-vm-package.cjs loads and reads, rather than a list."""
    package = (ROOT / PACKAGE).resolve()
    todo, used = [package / 'scripts/stage-vm-package.cjs'], set()
    while todo:
        file = todo.pop()
        name = str(file.relative_to(package))
        if name in used:
            continue
        used.add(name)
        if file.suffix == '.cjs':
            text = file.read_text()
            todo += [(file.parent / module).resolve() for module in re.findall(r"require\('(\.[^']+)'\)", text)]
            if name == 'scripts/stage-vm-package.cjs':
                todo += [package / read for read in re.findall(r"readFileSync\(path\.join\(root, '([^']+)'\)", text)]
    assert {'THIRD_PARTY.md', 'package.json', 'scripts/platform-packages.cjs', 'bin/platform.cjs'} <= used
    # The version in package.json is checked against the run's pins.env.
    assert used - files_in_the_image() == {'package.json'}


def test_every_file_of_the_package_is_in_one_of_the_lists():
    inside = files_in_the_image()
    files = subprocess.run(['git', 'ls-files', '.'], cwd=ROOT / PACKAGE, check=True, capture_output=True, text=True).stdout
    unknown = [f for f in files.split('\n') if f and f not in inside and f not in OUTSIDE and f.split('/')[0] not in OUTSIDE]
    assert unknown == []
    assert not inside & OUTSIDE


def test_the_npm_publish_checks_the_commit_of_the_run_before_it_uses_it():
    steps = yaml.safe_load(WORKFLOW.read_text())['jobs']['linux']['steps']
    [index] = [i for i, step in enumerate(steps) if 'check_vm_inputs.sh' in step.get('run', '')]
    download = next(i for i, step in enumerate(steps) if 'download-artifact' in step.get('uses', ''))
    success = next(i for i, step in enumerate(steps) if '.conclusion' in step.get('run', ''))
    assert success < index < download
    assert steps[index]['working-directory'] == '.'
    assert steps[index]['env']['VM_RUN_ID'] == '${{ inputs.vm_run_id }}'
    # The other jobs that use the run can publish nothing without this one.
    assert 'linux' in yaml.safe_load(WORKFLOW.read_text())['jobs']['publish']['needs']


def test_the_step_passes_the_commit_that_github_gives(tmp_path):
    steps = yaml.safe_load(WORKFLOW.read_text())['jobs']['linux']['steps']
    script = next(step['run'] for step in steps if 'check_vm_inputs.sh' in step.get('run', ''))
    # Stands in for gh, and for the script.
    (tmp_path / 'gh').write_text('#!/bin/sh\n[ "$2" = repos/o/r/actions/runs/7 ] || exit 9\necho \'{"head_sha":"abc"}\' | jq -r "$4"\n')
    (tmp_path / 'gh').chmod(0o755)
    (tmp_path / 'scripts').mkdir()
    (tmp_path / 'scripts/check_vm_inputs.sh').write_text('echo "checked $1"\n')
    env = {'PATH': f'{tmp_path}:{os.environ["PATH"]}', 'GITHUB_REPOSITORY': 'o/r', 'VM_RUN_ID': '7'}
    result = subprocess.run(['bash', '-e', '-c', script], cwd=tmp_path, env=env, capture_output=True, text=True)
    assert result.stdout == 'checked abc\n', result.stderr
