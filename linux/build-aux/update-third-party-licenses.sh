#!/bin/sh
# Writes data/licenses from Cargo.lock with cargo-about, the RPM spec's
# License tag and bundled Provides from data/licenses, and the Debian
# copyright file from every crate cargo vendor ships. CI runs it and fails
# when the committed files differ, so run it after every change to
# Cargo.lock and commit what it writes.
set -eu

expected_version="cargo-about 0.9.2"
root="$(cd "$(dirname "$0")/.." && pwd)"
# The Cargo workspace is the top of the repository.
workspace="$(cd "$root/.." && pwd)"

# Another version can render the same lock file differently, which CI
# would report as drift.
version="$(cargo about --version)"
if [ "$version" != "$expected_version" ]; then
    echo "update-third-party-licenses.sh: needs $expected_version, found $version" >&2
    exit 1
fi

cargo fetch --locked --manifest-path "$workspace/Cargo.toml"

# The app manifest, not the workspace, so the test-only crates and their
# dependencies stay out: tablepro-ssh, which builds the askpass helper,
# is one of the app's own dependencies. Not --offline: the git entries
# in about.toml fetch a license file from the crate's repository.
# When that fetch fails, cargo-about only warns and writes the SPDX template
# text instead, which would read as drift. So a failed fetch is tried again.
generate() {
    attempt=1
    while :; do
        status=0
        cargo about generate --locked --fail \
            --config "$root/about.toml" \
            --manifest-path "$root/crates/app/Cargo.toml" \
            --output-file "$2" \
            "$1" 2> "$log" || status=$?
        cat "$log" >&2
        if ! grep -q 'unable to retrieve' "$log"; then
            return "$status"
        fi
        if [ "$attempt" -ge 4 ]; then
            echo "update-third-party-licenses.sh: could not fetch the license files named above" >&2
            exit 1
        fi
        sleep $((attempt * 15))
        attempt=$((attempt + 1))
    done
}

# A crate with no license file cargo-about can read gets the SPDX template
# text, which names no copyright holder, and --fail lets that through.
# MPL-2.0's text has no holder to name, so its SPDX text is the license as
# the crate ships it. progenitor-client packages no LICENSE, and cargo-about
# 0.9.2 cannot fetch its repository's: the manifest's URL ends in .git.
# neo4rs and neo4rs-macros declare MIT but ship no text, in the crate or
# anywhere in neo4j-labs/neo4rs; attribute_licenses.py fills their holders in
# below. Every other crate with no readable text is still an error here.
attributed='^neo4rs(-macros)? '
fallbacks="$(mktemp)"
metadata="$(mktemp)"
log="$(mktemp)"
trap 'rm -f "$fallbacks" "$metadata" "$log"' EXIT
generate "$root/build-aux/about/fallbacks.hbs" "$fallbacks"
if grep -v ': MPL-2.0$' "$fallbacks" | grep -vE "$attributed" | grep -q '[^[:space:]]'; then
    echo "update-third-party-licenses.sh: no license file read for these crates; add or fix their [<crate>.clarify] entry in about.toml:" >&2
    grep -v ': MPL-2.0$' "$fallbacks" | grep -vE "$attributed" >&2
    exit 1
fi

cargo metadata --locked --format-version 1 --manifest-path "$workspace/Cargo.toml" > "$metadata"

for output in third-party.json THIRD-PARTY-NOTICE.md; do
    generate "$root/build-aux/about/$output.hbs" "$root/data/licenses/$output"
done

# cargo-about writes the SPDX template for a crate that ships no license file;
# fill the copyright holder in from the crate's authors in cargo metadata.
python3 "$root/build-aux/packaging/attribute_licenses.py" \
    --licenses "$root/data/licenses/third-party.json" \
    --notice "$root/data/licenses/THIRD-PARTY-NOTICE.md" \
    --metadata "$metadata"

# cargo-about cannot read the licenses of code a crate bundles in an
# archive, such as DuckDB's third_party in libduckdb-sys.
python3 "$root/build-aux/packaging/bundled_licenses.py" \
    --bundled "$root/build-aux/about/bundled" \
    --licenses "$root/data/licenses/third-party.json" \
    --notice "$root/data/licenses/THIRD-PARTY-NOTICE.md"

# The NOTICE files the Apache License 2.0 asks to ship, which cargo-about
# does not read.
python3 "$root/build-aux/packaging/crate_notices.py" \
    --licenses "$root/data/licenses/third-party.json" \
    --metadata "$metadata" \
    --output "$root/data/licenses/NOTICE"

python3 "$root/build-aux/packaging/license_metadata.py" write \
    --licenses "$root/data/licenses/third-party.json" \
    --license-file "$root/LICENSE" \
    --copyright "$root/build-aux/debian/copyright" \
    --spec "$root/build-aux/rpm/tablepro.spec" \
    --lock "$workspace/Cargo.lock" \
    --bundled "$root/build-aux/about/bundled" \
    --metadata "$metadata" \
    --about "$root/about.toml" \
    --source "$root/build-aux/about/source.json" \
    --texts "$root/build-aux/about/licenses"
