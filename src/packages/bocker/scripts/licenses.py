"""Collect the licence texts of everything compiled into a Bocker binary or
installed in its VM image, downloading each from where it is published.

    licenses.py rust MANIFEST TARGET OUT [--package NAME] [--features LIST]
                [--no-default-features] [--source URL]
                [--extra NAME VERSION LICENCE URL SHA256]...
    licenses.py go BINARY OUT [--vendor SOURCE.tar.gz] [--source URL]
    licenses.py alpine SOURCES.tar OUT --arch x64|arm64 [--source URL]
    licenses.py zig OUT --target TRIPLE

Each writes OUT/README.md, which lists every component with its licence, a
link to its source and links to its licence files, and a folder per component
holding those files. OUT is replaced.

rust: the crates linked into the binary cargo builds from MANIFEST for TARGET,
following normal dependencies from the root package (or --package); build
scripts, procedural macros and dev-dependencies don't end up in the binary.
Each crate's licence files come from its published source, which cargo has
downloaded; a workspace member without its own gets the workspace's, and a
crate that publishes none gets the SPDX texts its licence names. Rust's
standard library, linked in too, gets the licence files of rust-lang/rust at
the toolchain's commit. --source links workspace members to their source.
--extra adds a C library linked in too, from a licence file checked against
its SHA-256.

go: the modules a Go binary records in its build information, each
downloaded from the Go module proxy and checked against the h1: sum the
binary records, plus the LICENSE of Go at the toolchain's version. A binary
built from vendored sources records no sums; its modules come from the
vendor/ folder of the source archive given with --vendor (whose digest the
caller checks), after vendor/modules.txt confirms each one. The main module is
left out: its own licence ships beside the binary. --source links the archive.

alpine: the licence files in each upstream source archive (top level and
LICENSES/) and aports folder in bocker-vm-sources.tar, for the packages
installed on --arch; a package with none gets the SPDX texts its licences
name. --source links the bundle.

zig: the runtime code zig links into a Windows build, with licence files from
the zig toolchain's own copy of its sources: the mingw-w64 runtime, LLVM's
libunwind (for *-gnullvm targets) and zig's compiler-rt.

Downloads are cached in BOCKER_LICENSES_CACHE_PATH (default
~/.cache/bocker-licenses). BOCKER_SPDX_URL, BOCKER_GOPROXY,
BOCKER_GO_SOURCE_URL, BOCKER_RUST_SOURCE_URL, CARGO, RUSTC and ZIG override where
texts and tools come from (used by tests). A download that fails with a 429 or
5xx answer, or a dropped connection, is retried after 1, 2, 4, 8, 16 and 32
seconds; BOCKER_LICENSES_RETRY_DELAYS (seconds, space-separated) overrides them.
"""
import argparse
import base64
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile

SPDX = os.environ.get('BOCKER_SPDX_URL', 'https://raw.githubusercontent.com/spdx/license-list-data/v3.27.0/text/')
GOPROXY = os.environ.get('BOCKER_GOPROXY', 'https://proxy.golang.org').rstrip('/')
GO_SOURCE = os.environ.get('BOCKER_GO_SOURCE_URL', 'https://raw.githubusercontent.com/golang/go/')
RUST_SOURCE = os.environ.get('BOCKER_RUST_SOURCE_URL', 'https://raw.githubusercontent.com/rust-lang/rust/')
CACHE = Path(os.environ.get('BOCKER_LICENSES_CACHE_PATH') or Path.home() / '.cache' / 'bocker-licenses')
RUST_FILES = ['LICENSE-MIT', 'LICENSE-APACHE', 'COPYRIGHT']
ARCHES = {'x64': 'x86_64', 'arm64': 'aarch64'}

LICENSE_NAME = re.compile(r'^(licen[cs]e|copying|copyright|notice|unlicense|patents)([-._ ].*)?$', re.I)
NOT_LICENSE = ('.rs', '.go', '.c', '.h', '.py', '.json', '.toml', '.yml', '.yaml', '.sh', '.in', '.am', '.ac')
ARCHIVE = re.compile(r'\.(tar|tar\.gz|tgz|tar\.xz|txz|tar\.bz2|tbz2?|zip)$')
SPDX_WORDS = {'AND', 'OR', 'WITH'}


class Failure(Exception):
    pass


def licence_file(name):
    return bool(LICENSE_NAME.match(name)) and not name.lower().endswith(NOT_LICENSE)


# Seconds to wait before each retry of a download that failed for a reason
# that may pass (a 5xx or 429 answer, a dropped connection), about a minute in
# all: raw.githubusercontent.com has answered 503 for longer than 7 seconds.
RETRY_DELAYS = tuple(float(s) for s in os.environ.get('BOCKER_LICENSES_RETRY_DELAYS', '1 2 4 8 16 32').split())
RETRY_CODES = {429, 500, 502, 503, 504}


def fetch(url):
    """The body at url, retrying temporary failures; raises the last error."""
    for delay in (*RETRY_DELAYS, None):
        try:
            with urllib.request.urlopen(url, timeout=120) as response:
                return response.read()
        except urllib.error.HTTPError as error:
            if error.code not in RETRY_CODES or delay is None:
                raise
            reason = f'HTTP {error.code}'
        except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
            if delay is None:
                raise
            reason = getattr(error, 'reason', error)
        print(f'Downloading {url} failed ({reason}); retrying in {delay}s', file=sys.stderr)
        time.sleep(delay)


def download(url, missing_ok=False):
    """The body at url, from the cache when fetched before; None for a 404 if missing_ok."""
    key = hashlib.sha256(url.encode()).hexdigest()
    cached = CACHE / key
    if cached.is_file():
        return cached.read_bytes()
    try:
        data = fetch(url)
    except urllib.error.HTTPError as error:
        if missing_ok and error.code == 404:
            return None
        raise Failure(f'Downloading {url} failed: HTTP {error.code}') from None
    except (urllib.error.URLError, TimeoutError, ConnectionError) as error:
        raise Failure(f'Downloading {url} failed: {getattr(error, "reason", error)}') from None
    CACHE.mkdir(parents=True, exist_ok=True)
    partial = cached.with_name(key + '.part')
    partial.write_bytes(data)
    partial.replace(cached)
    return data


def spdx_ids(expression):
    """The licence and exception ids an SPDX expression names, in order."""
    ids = []
    for token in re.findall(r'[A-Za-z0-9.+-]+', expression):
        if token not in SPDX_WORDS and token not in ids:
            ids.append(token)
    return ids


def spdx_texts(expression, what):
    """{file name: (bytes, url)} for each id in expression, or a Failure naming what lacks one."""
    texts, unknown = {}, []
    for ident in spdx_ids(expression):
        for name in [ident, f'deprecated_{ident}']:
            url = SPDX + urllib.parse.quote(name) + '.txt'
            data = download(url, missing_ok=True)
            if data is not None:
                texts[f'{ident}.txt'] = (data, url)
                break
        else:
            unknown.append(ident)
    if unknown or not texts:
        raise Failure(f'{what} publishes no licence file, and SPDX has no text for '
                      f'{", ".join(unknown) or repr(expression)}.')
    return texts


class Index:
    """OUT/README.md and the folders it lists."""

    def __init__(self, out, title, intro):
        self.out = Path(out)
        self.title, self.intro = title, intro
        self.rows = []
        if self.out.exists():
            shutil.rmtree(self.out)
        self.out.mkdir(parents=True)

    def add(self, name, version, licence, sources, files, note=''):
        """files: {relative path: bytes}; sources: [(label, url)]."""
        links = []
        for relative, data in files.items():
            target = self.out / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            links.append(f'[{PurePosixPath(relative).name}]({urllib.parse.quote(relative, safe="/@+")})')
        source = ', '.join(f'[{label}]({url})' for label, url in sources)
        cell = lambda text: str(text).replace('|', '\\|')
        self.rows.append((name, version, f'| {cell(name)} | {cell(version)} | {cell(licence) or "—"} | {source} | '
                                          f'{", ".join(links)}{note} |'))

    def write(self):
        lines = [f'# {self.title}', '', self.intro, '',
                 '| Component | Version | Licence | Source | Licence files |', '|---|---|---|---|---|']
        lines += [row for _, _, row in sorted(self.rows)]
        (self.out / 'README.md').write_text('\n'.join(lines) + '\n')
        print(f'Wrote {len(self.rows)} components to {self.out / "README.md"}')


# --- rust -------------------------------------------------------------------

def licence_files_in(directory, stop):
    """{name: bytes} of the licence files in directory, or in its nearest parent up to stop that has any."""
    directory, stop = Path(directory).resolve(), Path(stop).resolve()
    while True:
        found = {p.name: p.read_bytes() for p in sorted(directory.iterdir()) if p.is_file() and licence_file(p.name)}
        if found or directory == stop or stop not in directory.parents:
            return found
        directory = directory.parent


def rust(args):
    cargo = os.environ.get('CARGO', 'cargo')
    command = [cargo, 'metadata', '--format-version', '1', '--locked', '--manifest-path', str(args.manifest),
               '--filter-platform', args.target]
    if args.features:
        command += ['--features', args.features]
    if args.no_default_features:
        command.append('--no-default-features')
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode:
        raise Failure(f'cargo metadata failed:\n{result.stderr}')
    metadata = json.loads(result.stdout)
    packages = {p['id']: p for p in metadata['packages']}
    nodes = {n['id']: n for n in metadata['resolve']['nodes']}
    if args.package:
        roots = [i for i, p in packages.items() if p['name'] == args.package and p.get('source') is None]
        if not roots:
            raise Failure(f'{args.manifest} has no workspace package {args.package}')
        root = roots[0]
    else:
        root = metadata['resolve']['root']
        if root is None:
            raise Failure(f'{args.manifest} is a virtual workspace: name the binary crate with --package')

    linked, queue = set(), [root]
    while queue:
        current = queue.pop()
        for dep in nodes[current]['deps']:
            if not any(kind['kind'] is None for kind in dep['dep_kinds']):
                continue
            package = packages[dep['pkg']]
            if any('proc-macro' in target['kind'] for target in package['targets']):
                continue
            if dep['pkg'] not in linked:
                linked.add(dep['pkg'])
                queue.append(dep['pkg'])

    index = Index(args.out, 'Licences of the Rust code in this binary',
                  "The crates this binary links, as cargo resolves them for its target, and Rust's standard "
                  "library. Each crate's licence files are copied from the source it publishes; where a crate "
                  "publishes none, the texts its licence names come from the SPDX licence list.")
    workspace = metadata['workspace_root']
    for ident in linked:
        package = packages[ident]
        name, version, licence = package['name'], package['version'], package.get('license') or ''
        directory = Path(package['manifest_path']).parent
        local = package.get('source') is None
        files = licence_files_in(directory, workspace if local else directory)
        if package.get('license_file'):
            path = directory / package['license_file']
            files.setdefault(path.name, path.read_bytes())
        source = package.get('source') or ''
        if local:
            sources = [('source', args.source)] if args.source else []
        elif source.startswith('git+'):
            sources = [('git', source[4:].split('#')[0])]
        else:
            sources = [('crates.io', f'https://crates.io/crates/{name}/{version}')]
        if package.get('repository'):
            sources.append(('repository', package['repository']))
        folder = f'{name}-{version}'
        note = ''
        if not files:
            texts = spdx_texts(licence or (package.get('license_file') or ''), f'{name} {version}')
            files = {n: data for n, (data, _) in texts.items()}
            sources += [(f'SPDX {n[:-4]}', url) for n, (_, url) in texts.items()]
            note = ' (SPDX texts: the crate publishes no licence file)'
        index.add(name, version, licence, sources, {f'{folder}/{n}': data for n, data in files.items()}, note)

    for name, version, licence, url, digest in args.extra or []:
        data = download(url)
        actual = hashlib.sha256(data).hexdigest()
        if actual != digest.lower():
            raise Failure(f'The licence of {name} {version} from {url} has SHA-256 {actual}, not the pinned {digest}')
        index.add(name, version, licence, [('licence', url)], {f'{name}-{version}/{PurePosixPath(url).name}': data})

    rustc = os.environ.get('RUSTC', 'rustc')
    verbose = subprocess.run([rustc, '-vV'], capture_output=True, text=True, check=True).stdout
    commit = re.search(r'^commit-hash: (\S+)', verbose, re.M).group(1)
    release = re.search(r'^rustc (\S+)', verbose, re.M).group(1)
    files = {f'rust-std-{release}/{f}': download(f'{RUST_SOURCE}{commit}/{f}') for f in RUST_FILES}
    index.add('Rust standard library', release, 'MIT OR Apache-2.0',
              [('rust-lang/rust', f'https://github.com/rust-lang/rust/tree/{commit}')], files)
    index.write()


# --- go ---------------------------------------------------------------------

MAGIC = b'\xff Go buildinf:'


def uvarint(data, pos):
    value = shift = 0
    while True:
        byte = data[pos]
        pos += 1
        value |= (byte & 0x7f) << shift
        if not byte & 0x80:
            return value, pos
        shift += 7


def buildinfo(path):
    """(Go version, [(module path, version, h1 sum, path, version as required)]) from a Go binary's
    build information. A replaced module has its replacement's path, version and sum; a binary built
    from vendored sources records no sums."""
    data = Path(path).read_bytes()
    pos = data.find(MAGIC)
    while pos >= 0 and pos % 16:
        pos = data.find(MAGIC, pos + 1)
    if pos < 0:
        raise Failure(f'{path} has no Go build information')
    if not data[pos + 15] & 2:
        raise Failure(f'{path} was built by a Go older than 1.18; its build information is not inline')
    pos += 32
    size, pos = uvarint(data, pos)
    version = data[pos:pos + size].decode()
    pos += size
    size, pos = uvarint(data, pos)
    modinfo = data[pos:pos + size]
    if len(modinfo) >= 33 and modinfo[-17] == ord('\n'):
        modinfo = modinfo[16:-16]
    modinfo = modinfo.decode()
    modules = []
    for line in modinfo.splitlines():
        fields = line.split('\t')
        if fields[0] == 'dep':
            path_, version_, sum_ = (fields + ['', ''])[1:4]
            modules.append((path_, version_, sum_, path_, version_))
        elif fields[0] == '=>':
            path_, version_, sum_ = (fields + ['', ''])[1:4]
            modules[-1] = (path_, version_, sum_) + modules[-1][3:]
    return version.split()[0], modules


def escape(text):
    return re.sub(r'[A-Z]', lambda m: '!' + m.group(0).lower(), text)


def h1(data):
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        summary = ''.join(f'{hashlib.sha256(archive.read(n)).hexdigest()}  {n}\n'
                          for n in sorted(archive.namelist()))
    return 'h1:' + base64.b64encode(hashlib.sha256(summary.encode()).digest()).decode()


def vendor_tree(archive):
    """(modules.txt modules {(path, version)}, {vendor/ path: bytes} of licence files) from a source archive."""
    listed, files = set(), {}
    with tarfile.open(archive) as tar:
        for member in tar:
            parts = PurePosixPath(member.name).parts
            if 'vendor' not in parts or not member.isfile():
                continue
            rest = '/'.join(parts[parts.index('vendor') + 1:])
            if rest == 'modules.txt':
                for line in tar.extractfile(member).read().decode().splitlines():
                    if line.startswith('# '):
                        words = line[2:].split()
                        listed.add(tuple(words[:2]))
                        if '=>' in words:
                            listed.add(tuple(words[:2] + words[words.index('=>') + 1:][:2]))
            elif licence_file(parts[-1]):
                files[rest] = tar.extractfile(member).read()
    return listed, files


def go(args):
    version, modules = buildinfo(args.binary)
    name = Path(args.binary).name
    vendored = vendor_tree(args.vendor) if args.vendor else None
    how = (f'Each module comes from the vendor/ folder of the source archive {name} was built from'
           if vendored else 'Each module is downloaded from the Go module proxy and checked against the sum '
           'the binary records')
    index = Index(args.out, f'Licences of the Go code in {name}',
                  f'The Go modules {name} records in its build information, and the Go standard library. '
                  f'{how}; its licence files are copied from the module root.'
                  + (f' {name} is built from {args.source}.' if args.source else ''))
    for path, module_version, recorded, required, required_version in modules:
        if not recorded:
            if vendored is None:
                raise Failure(f'{args.binary} records no sum for {path} {module_version}: it was built from '
                              'vendored sources. Pass the source archive with --vendor.')
            listed, files = vendored
            key = (required, required_version) if path == required else (required, required_version, path, module_version)
            if key not in listed:
                raise Failure(f'{path} {module_version} is in {args.binary} but not in vendor/modules.txt '
                              f'of {args.vendor}')
            root = required + '/'
            found = {f'{path}@{module_version}/{rel[len(root):]}': data for rel, data in files.items()
                     if rel.startswith(root) and '/' not in rel[len(root):]}
            if not found:
                raise Failure(f'{path} {module_version} has no licence file at vendor/{required}/ in {args.vendor}')
            sources = [('pkg.go.dev', f'https://pkg.go.dev/{path}@{module_version}')]
            if args.source:
                sources.append((f'vendor/{required}', args.source))
            index.add(path, module_version, '', sources, found)
            continue
        url = f'{GOPROXY}/{escape(path)}/@v/{escape(module_version)}.zip'
        data = download(url)
        actual = h1(data)
        if actual != recorded:
            raise Failure(f'{path} {module_version} from {url} has {actual}, but the binary records {recorded}')
        prefix = f'{path}@{module_version}/'
        files = {}
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            for name in sorted(archive.namelist()):
                rest = name[len(prefix):]
                if name.startswith(prefix) and '/' not in rest and licence_file(rest):
                    files[f'{path}@{module_version}/{rest}'] = archive.read(name)
        if not files:
            raise Failure(f'{path} {module_version} has no licence file at its module root ({url})')
        index.add(path, module_version, '', [('pkg.go.dev', f'https://pkg.go.dev/{path}@{module_version}'),
                                             ('module', url)], files)
    index.add('Go standard library', version, 'BSD-3-Clause',
              [('golang/go', f'https://github.com/golang/go/tree/{version}')],
              {f'{version}/LICENSE': download(f'{GO_SOURCE}{version}/LICENSE')})
    index.write()


# --- alpine -----------------------------------------------------------------

def archive_licences(name, data):
    """{path in archive: bytes} for licence files at the top of an upstream archive or under LICENSES/."""
    def wanted(member):
        parts = PurePosixPath(member).parts
        if parts and parts[0] == '.':
            parts = parts[1:]
        if not parts:
            return False
        if 'LICENSES' in parts[:2]:
            return True
        return len(parts) <= 2 and licence_file(parts[-1])

    found = {}
    if name.endswith('.zip'):
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            for member in archive.infolist():
                if not member.is_dir() and wanted(member.filename) and member.file_size < 1 << 20:
                    found[member.filename] = archive.read(member)
        return found
    with tarfile.open(fileobj=io.BytesIO(data), mode='r|*') as archive:
        for member in archive:
            if member.isfile() and wanted(member.name) and member.size < 1 << 20:
                found[member.name.removeprefix('./')] = archive.extractfile(member).read()
    return found


def alpine(args):
    arch = ARCHES[args.arch]
    with tarfile.open(args.bundle) as bundle:
        listed = json.loads(bundle.extractfile('sources.json').read())
        members = {}
        for member in bundle.getmembers():
            if member.isfile() and '/' in member.name:
                folder, name = member.name.split('/', 1)
                members.setdefault(folder, []).append((name, member))
        index = Index(args.out, 'Licences of the Alpine packages in this VM image',
                      f'The Alpine Linux {listed.get("alpine", "")} packages installed in the VM image, with '
                      'the licence files of each package\'s upstream source archives and aports folder from the '
                      'source bundle. Where a package has none, the texts its licences name come from the SPDX '
                      'licence list.')
        for entry in listed['packages']:
            if arch not in entry['arches']:
                continue
            folder = f"{entry['origin']}-{entry['version']}"
            licence = ' AND '.join(entry['licenses'])
            files = {}
            for name, member in sorted(members.get(folder, []), key=lambda item: item[0]):
                if '/' in name:
                    continue
                if ARCHIVE.search(name):
                    try:
                        found = archive_licences(name, bundle.extractfile(member).read())
                    except (tarfile.TarError, zipfile.BadZipFile, EOFError, OSError) as error:
                        print(f'Skipping {folder}/{name}: {error}', file=sys.stderr)
                        continue
                    files.update({f'{folder}/{name}/{path}': data for path, data in found.items()})
                elif licence_file(name):
                    files[f'{folder}/aports/{name}'] = bundle.extractfile(member).read()
            sources = [('aports', f"https://gitlab.alpinelinux.org/alpine/aports/-/commit/{entry['commit']}")]
            if args.source:
                sources.append((f'{folder}/ in the source bundle', args.source))
            note = ''
            if not files:
                texts = spdx_texts(licence, f"{entry['origin']} {entry['version']}")
                files = {f'{folder}/{n}': data for n, (data, _) in texts.items()}
                sources += [(f'SPDX {n[:-4]}', url) for n, (_, url) in texts.items()]
                note = ' (SPDX texts: the sources hold no licence file)'
            index.add(entry['origin'], entry['version'], licence, sources, files, note)
    index.write()


# --- zig --------------------------------------------------------------------

def zig_env():
    """(lib directory, version) of the zig toolchain cargo-zigbuild uses."""
    zig = os.environ.get('ZIG')
    commands = [[zig, 'env']] if zig else [['zig', 'env'], ['python3', '-m', 'ziglang', 'env']]
    for command in commands:
        try:
            result = subprocess.run(command, capture_output=True, text=True)
        except FileNotFoundError:
            continue
        fields = dict(re.findall(r'\b(lib_dir|version)"?\s*[:=]\s*"([^"]*)"', result.stdout))
        if result.returncode == 0 and 'lib_dir' in fields:
            return Path(fields['lib_dir']).resolve(), fields.get('version', '')
    raise Failure('zig is not installed: run the build through "uv run --group build", or install it from https://ziglang.org')


def zig(args):
    lib, version = zig_env()
    tree = f'https://github.com/ziglang/zig/tree/{version}'
    index = Index(args.out, 'Licences of the code zig links into this binary',
                  f'Runtime code that zig {version} links into a {args.target} build, with the licence files '
                  'of zig\'s own copy of each source.')
    wanted = [('zig compiler-rt', 'MIT', 'zig/LICENSE', lib.parent / 'LICENSE', tree)]
    if 'windows' in args.target:
        wanted.append(('mingw-w64 runtime', 'ZPL-2.1 AND others', 'mingw-w64/COPYING', lib / 'libc/mingw/COPYING',
                       f'{tree}/lib/libc/mingw'))
    if args.target.endswith('gnullvm'):
        wanted.append(('LLVM libunwind', 'Apache-2.0 WITH LLVM-exception', 'libunwind/LICENSE.TXT',
                       lib / 'libunwind/LICENSE.TXT', f'{tree}/lib/libunwind'))
    for name, licence, relative, path, source in wanted:
        if not path.is_file():
            raise Failure(f'zig {version} has no {path}')
        index.add(name, f'zig {version}', licence, [('zig', source)], {relative: path.read_bytes()})
    index.write()


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    commands = parser.add_subparsers(dest='command', required=True)
    command = commands.add_parser('rust')
    command.add_argument('manifest', type=Path)
    command.add_argument('target')
    command.add_argument('out', type=Path)
    command.add_argument('--package')
    command.add_argument('--features')
    command.add_argument('--no-default-features', action='store_true')
    command.add_argument('--source')
    command.add_argument('--extra', nargs=5, action='append', metavar=('NAME', 'VERSION', 'LICENCE', 'URL', 'SHA256'))
    command = commands.add_parser('go')
    command.add_argument('binary', type=Path)
    command.add_argument('out', type=Path)
    command.add_argument('--vendor', type=Path)
    command.add_argument('--source')
    command = commands.add_parser('alpine')
    command.add_argument('bundle', type=Path)
    command.add_argument('out', type=Path)
    command.add_argument('--arch', choices=sorted(ARCHES), required=True)
    command.add_argument('--source')
    command = commands.add_parser('zig')
    command.add_argument('out', type=Path)
    command.add_argument('--target', required=True)
    args = parser.parse_args()
    try:
        {'rust': rust, 'go': go, 'alpine': alpine, 'zig': zig}[args.command](args)
    except Failure as error:
        print(error, file=sys.stderr)
        sys.exit(1)


if __name__ == '__main__':
    main()
