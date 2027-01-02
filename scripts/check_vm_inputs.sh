#!/bin/sh
# Check that the VM image of a "Bocker VM image release" run is still the one
# that this commit would give:
#   scripts/check_vm_inputs.sh COMMIT     the commit of the run
#   scripts/check_vm_inputs.sh --list     the files that go into the image
# It fails if a file that goes into the VM image or its packages differs
# between COMMIT and HEAD. Bocker itself is in the image, so any change to its
# code counts, with the CLI reference that `bocker ui` serves (cli-tour.html),
# and so do the licence notices in THIRD_PARTY.md and the versions
# of Rust (rust-toolchain.toml), Zig and cargo-zigbuild (uv.lock).
# READMEs, changelogs, workflows and the other npm packages don't. The version
# in package.json doesn't either: bocker-npm-publish.yml compares it with the
# run's pins.env.
set -eu

cd "$(dirname "$0")/.."
package=src/packages/bocker
scripts=$package/scripts
set -- "${1:-}" \
    "$package/src" "$package/Cargo.toml" "$package/Cargo.lock" "$package/build.rs" "$package/guest" \
    "$package/docs/cli-tour/cli-tour.html" \
    "$scripts/build-linux.sh" "$scripts/build-guest.sh" "$scripts/youki-build.sh" "$scripts/youki-*.patch" \
    "$scripts/fetch-buildkit.sh" "$scripts/buildkit.pins" "$scripts/licenses.py" \
    "$scripts/guest-archive.py" "$scripts/guest-release.py" "$scripts/stage-vm-package.cjs" \
    "$scripts/platform-packages.cjs" "$package/bin/platform.cjs" "$package/THIRD_PARTY.md" \
    rust-toolchain.toml uv.lock "src/platform-packages/bocker-vm-*" \
    ":(exclude)src/platform-packages/*/README.md" ":(exclude)src/platform-packages/*/CHANGELOG.md"
run=$1
shift

if [ "$run" = --list ]; then
    git ls-files -- "$@"
    exit
fi
case "$run" in
"" | *[!0-9a-f]*)
    echo "usage: scripts/check_vm_inputs.sh COMMIT | --list" >&2
    exit 2
    ;;
esac

# A checkout in a workflow holds only its own commit.
git cat-file -e "$run^{commit}" 2>/dev/null || git fetch --quiet --depth=1 origin "$run"
changes=$(git diff --name-only --no-renames "$run" HEAD -- "$@")
if [ -n "$changes" ]; then
    {
        echo "The VM image release run was made from commit $run."
        echo "These files go into the VM image or its packages, and have changed since then:"
        echo "$changes" | sed 's/^/  /'
        echo "Run Bocker VM image release again, and use the ID of the new run."
    } >&2
    exit 1
fi
echo "Nothing that goes into the VM image or its packages has changed since commit $run."
