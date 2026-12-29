"""Check that an npm publish run takes youki from the VM image release run
instead of compiling it again, and only a youki built from the same version,
patches and build script. Stand-ins replace cargo and the downloads.
"""

import os
from pathlib import Path
import shutil
import subprocess

import pytest
import yaml

ROOT = Path(__file__).resolve().parents[3]
PACKAGE = ROOT / 'src/packages/bocker'
WORKFLOWS = ROOT / '.github/workflows'

CARGO = """#!/bin/sh
echo "$*" >> "$LOG"
while [ $# -gt 0 ]; do
    case "$1" in
    --target) target=$2 ;;
    --target-dir) dir=$2 ;;
    esac
    shift
done
mkdir -p "$dir/$target/release"
echo 'a new bocker' > "$dir/$target/release/bocker"
"""
LICENSES = """import pathlib, sys
out = pathlib.Path(sys.argv[4])
out.mkdir(parents=True)
(out / 'README.md').write_text('written by this build')
"""


class Project:
    """A copy of the build scripts, with a built youki for each architecture."""

    def __init__(self, tmp):
        self.root = tmp / 'bocker'
        (self.root / 'scripts').mkdir(parents=True)
        for name in ['build-linux.sh', 'youki-build.sh', 'licenses.py']:
            shutil.copy(PACKAGE / 'scripts' / name, self.root / 'scripts')
        for patch in (PACKAGE / 'scripts').glob('youki-*.patch'):
            shutil.copy(patch, self.root / 'scripts')
        for arch in ['x64', 'arm64']:
            native = self.root / f'native/linux-{arch}'
            (native / 'licenses/youki/serde').mkdir(parents=True)
            (native / 'licenses/bocker').mkdir()
            (native / 'bocker').write_text('bocker')
            (native / 'youki').write_text(f'youki {arch}')
            (native / 'youki').chmod(0o755)
            (native / 'youki-LICENSE').write_text('Apache')
            (native / 'licenses/youki/serde/LICENSE').write_text('MIT')
        self.log = tmp / 'log'
        self.log.write_text('')
        self.bin = tmp / 'bin'
        self.bin.mkdir()
        self.tool('cargo', CARGO)
        self.tool('rustup', '#!/bin/sh\necho /usr/bin/rustc\n')
        self.tool('curl', '#!/bin/sh\necho "curl $*" >> "$LOG"\nexit 1\n')
        (tmp / 'licenses.py').write_text(LICENSES)
        self.env = {
            **os.environ,
            'PATH': f'{self.bin}:{os.environ["PATH"]}',
            'LOG': str(self.log),
            'BOCKER_LICENSES_PY_PATH': str(tmp / 'licenses.py'),
            'CC_x86_64_unknown_linux_musl': 'cc',
            'CC_aarch64_unknown_linux_musl': 'cc',
        }

    def tool(self, name, text):
        (self.bin / name).write_text(text)
        (self.bin / name).chmod(0o755)

    def sh(self, script, *args, **env):
        command = ['sh', str(self.root / 'scripts' / script), *map(str, args)]
        return subprocess.run(command, env={**self.env, **env}, cwd=self.root, capture_output=True, text=True)

    def pack(self, arch):
        file = self.root / f'dist/youki-linux-{arch}.tar'
        result = self.sh('youki-build.sh', 'pack', arch, file)
        assert result.returncode == 0, result.stderr
        shutil.rmtree(self.root / 'native')
        return file


@pytest.fixture
def project(tmp_path):
    return Project(tmp_path)


class TestReuse:
    @pytest.mark.parametrize('arch', ['x64', 'arm64'])
    def test_a_build_takes_a_packed_youki_and_compiles_only_bocker(self, project, arch):
        file = project.pack(arch)
        result = project.sh('build-linux.sh', arch, BOCKER_YOUKI_BUILD_PATH=str(file))
        assert result.returncode == 0, result.stderr
        native = project.root / f'native/linux-{arch}'
        assert (native / 'bocker').read_text() == 'a new bocker\n'
        assert (native / 'youki').read_text() == f'youki {arch}'
        assert (native / 'youki').stat().st_mode & 0o777 == 0o755
        assert (native / 'youki-LICENSE').read_text() == 'Apache'
        assert (native / 'licenses/youki/serde/LICENSE').read_text() == 'MIT'
        assert (native / 'licenses/bocker/README.md').read_text() == 'written by this build'
        [build] = project.log.read_text().splitlines()
        assert 'youki' not in build

    def test_takes_rust_from_the_repository_only_in_a_checkout(self, project):
        file = project.pack('x64')
        # An installed npm package can be in someone else's project.
        checkout = project.root.parent / 'repo/src/packages/bocker'
        installed = project.root.parent / 'app/node_modules/@sugatoray-ai/bocker'
        for root, expected in [(checkout, '+1.2.3 '), (installed, '+stable ')]:
            shutil.copytree(project.root, root)
            (root.parents[2] / 'rust-toolchain.toml').write_text('# channel = "0.0.1"\n[toolchain]\nchannel = "1.2.3" # why\n')
            project.root = root
            project.log.write_text('')
            if root == checkout:
                (root.parents[1] / 'platform-packages').mkdir()
            result = project.sh('build-linux.sh', 'x64', BOCKER_YOUKI_BUILD_PATH=str(file))
            assert result.returncode == 0, result.stderr
            assert project.log.read_text().startswith(expected)

    def test_a_relative_path_works(self, project):
        project.pack('x64')
        result = project.sh('build-linux.sh', 'x64', BOCKER_YOUKI_BUILD_PATH='dist/youki-linux-x64.tar')
        assert result.returncode == 0, result.stderr

    @pytest.mark.parametrize('name', ['build-linux.sh', 'youki-rootless.patch', 'youki-proc-mounts.patch', 'youki-state-file.patch', 'youki-exec-user.patch', 'youki-setgroups.patch', 'youki-terminal-newlines.patch', 'licenses.py'])
    def test_refuses_a_youki_from_other_inputs(self, project, name):
        file = project.pack('x64')
        with open(project.root / 'scripts' / name, 'a') as script:
            script.write('\n# changed\n')
        self.refused(project, file, f'scripts/{name}')

    def test_refuses_a_youki_that_lacks_a_new_patch(self, project):
        file = project.pack('x64')
        (project.root / 'scripts/youki-security.patch').write_text('fix')
        self.refused(project, file, 'youki-security.patch')

    def test_refuses_the_other_architecture(self, project):
        file = project.pack('arm64')
        self.refused(project, file, 'linux-arm64')

    def test_refuses_a_missing_file(self, project):
        project.pack('x64')
        self.refused(project, project.root / 'none.tar', 'none.tar')

    def refused(self, project, file, reason):
        result = project.sh('build-linux.sh', 'x64', BOCKER_YOUKI_BUILD_PATH=str(file))
        assert result.returncode != 0
        assert reason in result.stderr
        # It stops before it compiles anything.
        assert project.log.read_text() == ''
        assert not (project.root / 'native').exists()

    def test_packs_only_a_complete_build(self, project):
        (project.root / 'native/linux-x64/youki').unlink()
        result = project.sh('youki-build.sh', 'pack', 'x64', project.root / 'dist/youki.tar')
        assert result.returncode != 0
        assert not (project.root / 'dist/youki.tar').exists()

    def test_usage(self, project):
        for args in [[], ['pack', 'riscv64', 'x'], ['send', 'x64', 'x'], ['unpack', 'x64', 'x']]:
            result = project.sh('youki-build.sh', *args)
            assert result.returncode == 2 and 'usage' in result.stderr


class TestWorkflows:
    def steps(self, name, job):
        return yaml.safe_load((WORKFLOWS / name).read_text())['jobs'][job]['steps']

    def test_the_vm_image_release_keeps_the_youki_of_its_images(self):
        steps = self.steps('bocker-vm-release.yml', 'build')
        runs = [step.get('run', '') for step in steps]
        build = next(i for i, run in enumerate(runs) if 'build-linux.sh' in run)
        pack = next(i for i, run in enumerate(runs) if 'youki-build.sh pack ${{ matrix.arch }}' in run)
        assert build < pack
        assert 'BOCKER_YOUKI_BUILD_PATH' not in (WORKFLOWS / 'bocker-vm-release.yml').read_text(), 'it always compiles youki'
        [upload] = [step['with'] for step in steps if step.get('with', {}).get('name') == 'youki-${{ matrix.arch }}']
        assert upload['path'].endswith('/dist/youki-linux-${{ matrix.arch }}.tar')
        # As long as the images, which the same npm publish needs.
        [image] = [step['with'] for step in steps if step.get('with', {}).get('name') == 'vm-image-${{ matrix.arch }}']
        assert upload['retention-days'] == image['retention-days'] == 14

    def test_the_npm_publish_uses_it_after_the_check_of_the_run(self):
        steps = self.steps('bocker-npm-publish.yml', 'linux')
        check = next(i for i, step in enumerate(steps) if 'actions/runs/$VM_RUN_ID' in step.get('run', ''))
        download = next(i for i, step in enumerate(steps) if step.get('with', {}).get('pattern') == 'youki-*')
        build = next(i for i, step in enumerate(steps) if 'build-linux.sh' in step.get('run', ''))
        assert check < download < build
        assert steps[download]['with']['run-id'] == '${{ inputs.vm_run_id }}'
        assert steps[download]['with']['merge-multiple'] is True
        folder = steps[download]['with']['path'].removeprefix('${{ env.PACKAGE }}/')
        for arch in ['x64', 'arm64']:
            assert f'BOCKER_YOUKI_BUILD_PATH={folder}/youki-linux-{arch}.tar sh scripts/build-linux.sh {arch}' in steps[build]['run']

    def test_the_main_package_ships_every_build_script(self):
        assert '"scripts/youki-build.sh"' in (PACKAGE / 'package.json').read_text()
