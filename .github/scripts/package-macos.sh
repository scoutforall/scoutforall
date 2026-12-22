#!/usr/bin/env bash
# The assets of macOS in dist/, from the apps built for both architectures
# and their SBOMs: for each target the bare binary and the archive, and the
# universal archive. Every binary is run (Rosetta for the Intel one) before
# anything is uploaded.
#
#     package-macos.sh <version>
#
# Reads target/<target>/release/scout4all-desktop and sbom/<target>.cdx.json.
set -euo pipefail

version="${1:-}"
[ -n "${version}" ] || { echo "usage: package-macos.sh <version>" >&2; exit 1; }
targets=(aarch64-apple-darwin x86_64-apple-darwin)

die() { echo "error: $*" >&2; exit 1; }

# the line the self update of the released clients checks
reports_version() {
    [ "$("$1" --version)" = "scout4all ${version}" ] || die "$1 does not report scout4all ${version}"
}

rm -rf package dist
mkdir -p package/universal dist
binaries=()
for target in "${targets[@]}"; do
    source="target/${target}/release/scout4all-desktop"
    asset="scout4all-${target}"
    mkdir -p "package/${target}"
    cp "${source}" "package/${target}/scout4all"
    cp "sbom/${target}.cdx.json" "package/${target}/scout4all.cdx.json"
    cp "${source}" "dist/${asset}"
    tar cvzf "dist/${asset}.tar.gz" -C "package/${target}" scout4all scout4all.cdx.json
    reports_version "dist/${asset}"
    binaries+=("dist/${asset}")
done

# a single download for both, so that nobody has to know which chip their mac
# has: its name carries no target, so that the self update of older clients
# never picks it
universal=package/universal/scout4all
lipo -create "${binaries[@]}" -output "${universal}"
chmod +x "${universal}"
lipo "${universal}" -verify_arch arm64 x86_64 || die "unexpected architectures: $(lipo -archs "${universal}")"
reports_version "${universal}"
tar cvzf dist/scout4all-macos.tar.gz -C package/universal scout4all

# the self update picks the first asset with its target in the name: only the
# bare binary and the archive may carry it, the bare binary first
for target in "${targets[@]}"; do
    [ "$(cd dist && printf '%s\n' *"${target}"* | LC_ALL=C sort | tr '\n' ' ')" \
        = "scout4all-${target} scout4all-${target}.tar.gz " ] || die "unexpected assets for ${target}"
done
