"""Assemble a guest image release and the sources it must ship with.

    guest-release.py list SOURCES.json ROOTFS.tar.gz...
    guest-release.py fetch SOURCES.json BUNDLE.tar
    guest-release.py assemble DIST BUNDLE.tar OUT

The guest image holds Alpine packages under the GPL and LGPL (the kernel,
BusyBox, e2fsprogs, nftables and others), and youki in it links Alpine's
libseccomp statically. Distributing the image means offering their
corresponding sources from the same place, so each release carries them.

`list` reads Alpine's package database (/lib/apk/db/installed) from each
image's root filesystem and writes one entry per source package (origin),
with its version, the aports commit it was built from, its licences and the
architectures it is in. guest/sources.extra adds sources for code linked
into the image's own binaries.

`fetch` downloads each origin's aports directory (APKBUILD, patches, config
files) at that commit from Alpine's GitLab, and the files its APKBUILD's
`source` names from Alpine's distfiles mirror, or from the upstream URL when
the mirror doesn't have one. Every file must match the APKBUILD's
sha512sums. The bundle is a reproducible tar: one ORIGIN-VERSION/ folder
per entry, which abuild can build from, plus sources.json and a README.
APKBUILDs are shell scripts, so this runs them with bash (without the
environment) to read `source` for each architecture. Downloads are cached
in $BOCKER_SOURCES_CACHE_PATH (default ~/.cache/bocker-guest/sources).
$BOCKER_APORTS_URL and $BOCKER_DISTFILES_URL name other servers, for tests.

`assemble` checks dist/guest/linux-x64/ and linux-arm64/ against their
manifests and package.json's version, copies them into OUT with the names
`bocker machine fetch` downloads (bocker-guest-linux-ARCH-FILE), adds the
bundle and its sources.json, and writes SHA256SUMS. It prints the release
tag and the manifest pins the macOS and Windows clients are built with.
"""
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import sys
import tarfile
import tempfile
import urllib.error
import urllib.parse
import urllib.request

PACKAGE = Path(__file__).resolve().parents[1]
EXTRA = PACKAGE / 'guest/sources.extra'
ALPINE = '3.22'
APORTS = 'https://gitlab.alpinelinux.org/api/v4/projects/alpine%2Faports/repository/archive.tar.gz'
DISTFILES = f'https://distfiles.alpinelinux.org/distfiles/v{ALPINE}/'
REPOSITORIES = ('main', 'community')
ARCHES = {'x64': 'x86_64', 'arm64': 'aarch64'}

README = """Sources for the Bocker guest image

Each ORIGIN-VERSION folder holds Alpine's packaging for one source package in
the guest image (its APKBUILD, patches and config files, from aports at the
commit that built the binary package) and the source archives the APKBUILD
names, each checked against the APKBUILD's sha512sums. Build one with
Alpine's abuild from inside its folder.

sources.json lists every folder with the version, aports commit, licences,
binary packages and architectures it covers. The guest image records the
same commits and licences in /lib/apk/db/installed.

libseccomp is linked into the image's youki binary; see THIRD_PARTY.md in the
Bocker package for relinking it.
"""


class Failure(Exception):
    pass


# --- list -------------------------------------------------------------------

def installed(rootfs):
    """The packages in a root filesystem archive's apk database."""
    with tarfile.open(rootfs) as tar:
        try:
            member = tar.extractfile('lib/apk/db/installed')
        except KeyError:
            member = None
        if member is None:
            raise Failure(f"{rootfs} has no lib/apk/db/installed")
        text = member.read().decode()
    packages = []
    for block in text.split('\n\n'):
        fields = {}
        for line in block.splitlines():
            if len(line) > 2 and line[1] == ':' and line[0] in 'PVALoc':
                fields[line[0]] = line[2:]
        if 'P' in fields:
            packages.append(fields)
    return packages


def extra_sources():
    entries = []
    for line in EXTRA.read_text().splitlines():
        if not line.strip() or line.startswith('#'):
            continue
        origin, version, commit, licence, *packages = line.split()
        entries.append((origin, version, commit, licence, packages))
    return entries


def list_sources(out, rootfs_paths):
    groups = {}
    seen_arches = set()

    def add(origin, version, commit, licence, package, arch):
        entry = groups.setdefault((origin, version, commit), {
            'origin': origin, 'version': version, 'commit': commit,
            'licenses': set(), 'packages': set(), 'arches': set(),
        })
        entry['licenses'].add(licence)
        entry['packages'].add(package)
        entry['arches'].add(arch)

    for rootfs in rootfs_paths:
        for package in installed(rootfs):
            name, version = package['P'], package.get('V', '?')
            if not package.get('c'):
                raise Failure(f"{name} {version} doesn't record the aports commit it was built from")
            seen_arches.add(package['A'])
            add(package.get('o', name), version, package['c'], package.get('L', ''), name, package['A'])
    for origin, version, commit, licence, packages in extra_sources():
        for arch in seen_arches:
            for package in packages or [origin]:
                add(origin, version, commit, licence, package, arch)

    listed = []
    for key in sorted(groups):
        entry = groups[key]
        listed.append({**entry, **{field: sorted(entry[field]) for field in ('licenses', 'packages', 'arches')}})
    Path(out).write_text(json.dumps({'alpine': ALPINE, 'packages': listed}, indent=2) + '\n')


# --- fetch ------------------------------------------------------------------

def cache_dir():
    configured = os.environ.get('BOCKER_SOURCES_CACHE_PATH')
    if configured:
        return Path(configured)
    base = os.environ.get('XDG_CACHE_HOME') or os.path.join(os.path.expanduser('~'), '.cache')
    return Path(base) / 'bocker-guest' / 'sources'


def download(url):
    """The body at url, or None when the server says 404."""
    try:
        with urllib.request.urlopen(url, timeout=120) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return None
        raise Failure(f'download {url}: HTTP {error.code}') from None
    except (urllib.error.URLError, OSError) as error:
        raise Failure(f'download {url}: {error}') from None


def keep(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + '.part')
    temporary.write_bytes(data)
    temporary.replace(path)


def aports_directory(origin, commit):
    """{relative name: bytes} of aports' REPO/ORIGIN at commit."""
    cache = cache_dir() / 'aports' / commit / origin
    for repository in REPOSITORIES:
        cached = cache / f'{repository}.tar.gz'
        if cached.exists():
            return unpack_aports(cached.read_bytes(), repository, origin)
    base = os.environ.get('BOCKER_APORTS_URL', APORTS)
    for repository in REPOSITORIES:
        query = urllib.parse.urlencode({'sha': commit, 'path': f'{repository}/{origin}'}, safe='/')
        data = download(f'{base}?{query}')
        if data is None:
            continue
        files = unpack_aports(data, repository, origin)
        if 'APKBUILD' in files:
            keep(cache / f'{repository}.tar.gz', data)
            return files
    raise Failure(f'aports has no main/{origin} or community/{origin} at {commit}')


def unpack_aports(data, repository, origin):
    files = {}
    with tarfile.open(fileobj=io.BytesIO(data)) as tar:
        for member in tar.getmembers():
            parts = PurePosixPath(member.name).parts
            if len(parts) < 4 or parts[1:3] != (repository, origin) or not member.isfile():
                continue
            relative = PurePosixPath(*parts[3:])
            if relative.is_absolute() or '..' in relative.parts:
                raise Failure(f'unsafe path {member.name} in the aports archive for {origin}')
            files[str(relative)] = tar.extractfile(member).read()
    return files


EVALUATE = r'''
set -e
. ./APKBUILD
printf 'name %s\nversion %s-r%s\n' "$pkgname" "$pkgver" "$pkgrel"
for item in $source; do printf 'source %s\n' "$item"; done
printf '%s\n' "$sha512sums" | while read -r sum file; do
    if [ -n "$sum" ]; then printf 'sum %s %s\n' "$sum" "$file"; fi
done
'''


def evaluate(files, arch):
    """(pkgname, version, [source items], {file: sha512}) for one architecture."""
    with tempfile.TemporaryDirectory(prefix='bocker-apkbuild-') as directory:
        for name, data in files.items():
            path = Path(directory) / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        triple = f'{arch}-alpine-linux-musl'
        env = {'PATH': '/usr/bin:/bin', 'CARCH': arch, 'CBUILD': triple, 'CHOST': triple,
               'CTARGET': triple, 'startdir': directory, 'srcdir': f'{directory}/src', 'pkgdir': f'{directory}/pkg'}
        result = subprocess.run(['bash', '-c', EVALUATE], cwd=directory, env=env,
                                capture_output=True, text=True, timeout=60)
    if result.returncode:
        raise Failure(f'read the APKBUILD for {arch}: {result.stderr.strip()}')
    name = version = None
    sources, sums = [], {}
    for line in result.stdout.splitlines():
        kind, _, rest = line.partition(' ')
        if kind == 'name':
            name = rest
        elif kind == 'version':
            version = rest
        elif kind == 'source':
            sources.append(rest)
        elif kind == 'sum':
            digest, _, file = rest.partition(' ')
            sums[file] = digest
    return name, version, sources, sums


def source_file(item):
    """(file name, URL or None) for one `source` item, as abuild reads it."""
    if '::' in item:
        name, url = item.split('::', 1)
        return name, url
    if '://' in item:
        return item.rsplit('/', 1)[1], item
    return item, None


def distfile(name, url, digest, origin):
    cached = cache_dir() / 'distfiles' / digest
    if cached.exists():
        return cached.read_bytes()
    mirror = os.environ.get('BOCKER_DISTFILES_URL', DISTFILES) + urllib.parse.quote(name)
    for location in (mirror, url):
        data = download(location)
        if data is None:
            continue
        if hashlib.sha512(data).hexdigest() != digest:
            raise Failure(f"{name} from {location} doesn't match the sha512 in {origin}'s APKBUILD")
        keep(cached, data)
        return data
    raise Failure(f'{name} for {origin} is neither on the distfiles mirror nor at {url}')


def bundle_entry(entry):
    """{file name: bytes} for one sources.json entry."""
    origin, version = entry['origin'], entry['version']
    files = aports_directory(origin, entry['commit'])
    if 'APKBUILD' not in files:
        raise Failure(f'aports {origin} at {entry["commit"]} has no APKBUILD')
    out = dict(files)
    for arch in entry['arches']:
        name, built, sources, sums = evaluate(files, arch)
        if built != version:
            raise Failure(f'aports {origin} at {entry["commit"]} builds {name} {built}, not {version}')
        for item in sources:
            file, url = source_file(item)
            digest = sums.get(file)
            if digest is None:
                raise Failure(f"{origin}'s APKBUILD has no sha512 for {file}")
            if url is None:
                data = files.get(file)
                if data is None:
                    raise Failure(f"{origin}'s APKBUILD names {file}, which aports doesn't have")
                if hashlib.sha512(data).hexdigest() != digest:
                    raise Failure(f"{file} in aports {origin} doesn't match the sha512 in its APKBUILD")
            elif file not in out:
                out[file] = distfile(file, url, digest, origin)
    return out


def write_tar(path, members, epoch):
    """A reproducible tar of {name: bytes}, with a directory entry per folder."""
    names = set(members)
    for name in members:
        parent = PurePosixPath(name).parent
        while str(parent) != '.':
            names.add(str(parent) + '/')
            parent = parent.parent
    with tarfile.open(path, 'w', format=tarfile.PAX_FORMAT) as tar:
        for name in sorted(names, key=lambda n: n.rstrip('/')):
            info = tarfile.TarInfo(name.rstrip('/'))
            info.mtime = epoch
            info.uid = info.gid = 0
            info.uname = info.gname = ''
            if name.endswith('/'):
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                tar.addfile(info)
            else:
                info.mode = 0o644
                info.size = len(members[name])
                tar.addfile(info, io.BytesIO(members[name]))


def fetch(sources_path, out):
    listed = json.loads(Path(sources_path).read_text())
    members = {'README': README.encode(),
               'sources.json': (json.dumps(listed, indent=2) + '\n').encode()}
    for entry in listed['packages']:
        folder = f"{entry['origin']}-{entry['version']}"
        for name, data in bundle_entry(entry).items():
            members[f'{folder}/{name}'] = data
    epoch = int(os.environ.get('SOURCE_DATE_EPOCH', '0'))
    out = Path(out)
    temporary = out.with_name(out.name + '.part')
    write_tar(temporary, members, epoch)
    temporary.replace(out)
    print(f"Wrote {out}: {len(listed['packages'])} source packages")


# --- assemble ---------------------------------------------------------------

def sha256(path):
    digest = hashlib.sha256()
    with open(path, 'rb') as file:
        for chunk in iter(lambda: file.read(1 << 20), b''):
            digest.update(chunk)
    return digest.hexdigest()


def assemble(dist, bundle, out):
    version = json.loads((PACKAGE / 'package.json').read_text())['version']
    dist, out = Path(dist), Path(out)
    if out.exists() and any(out.iterdir()):
        raise Failure(f"{out} isn't empty")
    copies = {}
    pins = {}
    for arch in ARCHES:
        folder = dist / f'linux-{arch}'
        if not (folder / 'manifest.json').exists():
            raise Failure(f'linux-{arch} is missing from {dist}')
        manifest = json.loads((folder / 'manifest.json').read_text())
        if manifest.get('bocker') != version:
            raise Failure(f"linux-{arch} was built for Bocker {manifest.get('bocker')}, not {version}")
        for name, expected in manifest['files'].items():
            path = folder / name
            if not path.exists() or path.stat().st_size != expected['size'] or sha256(path) != expected['sha256']:
                raise Failure(f"linux-{arch}/{name} doesn't match its manifest")
            copies[f'bocker-guest-linux-{arch}-{name}'] = path
        for name in ('manifest.json', 'SHA256SUMS'):
            copies[f'bocker-guest-linux-{arch}-{name}'] = folder / name
        pins[arch] = sha256(folder / 'manifest.json')
    with tarfile.open(bundle) as tar:
        member = tar.extractfile('sources.json')
        sources = member.read()
    out.mkdir(parents=True, exist_ok=True)
    for name, path in copies.items():
        shutil.copyfile(path, out / name)
    shutil.copyfile(bundle, out / 'bocker-guest-sources.tar')
    (out / 'bocker-guest-sources.json').write_bytes(sources)
    names = sorted(path.name for path in out.iterdir() if path.name != 'SHA256SUMS')
    (out / 'SHA256SUMS').write_text(''.join(f'{sha256(out / name)}  {name}\n' for name in names))
    print(f'BOCKER_RELEASE_TAG=bocker-v{version}')
    for arch, pin in pins.items():
        print(f'BOCKER_GUEST_IMAGE_SHA256_{arch.upper()}={pin}')


def main(args):
    try:
        if len(args) >= 3 and args[0] == 'list':
            list_sources(args[1], args[2:])
        elif len(args) == 3 and args[0] == 'fetch':
            fetch(args[1], args[2])
        elif len(args) == 4 and args[0] == 'assemble':
            assemble(args[1], args[2], args[3])
        else:
            print(__doc__.split('\n\n')[1], file=sys.stderr)
            return 2
    except Failure as failure:
        print(f'guest-release: {failure}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
