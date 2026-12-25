#!/usr/bin/env bash
#
# Load the built Elasticsearch, InfluxDB, SurrealDB, Typesense and Weaviate plugins and connect each one to a local
# HTTPS server that has a private CA and asks for a client certificate. Checks that the driver trusts the chosen CA
# file and no other, that it sends the client certificate, and that Elasticsearch accepts a _bulk from the editor.
# No database is needed: the server only answers what the drivers ask while connecting.
#
# Usage, after verify.sh plugins:
#   scripts/probes/check-http-driver-tls.sh <DerivedData>/Build/Products/Debug

set -euo pipefail

PRODUCTS="${1:?usage: check-http-driver-tls.sh <DerivedData>/Build/Products/Debug}"
HERE="$(cd "$(dirname "$0")" && pwd)"
WORK="$(mktemp -d)"
SERVER=""
trap '[ -n "$SERVER" ] && { kill "$SERVER"; wait "$SERVER"; } 2> /dev/null || true; rm -rf "$WORK"' EXIT

ca() {
    openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=$2" \
        -keyout "$WORK/$1.key" -out "$WORK/$1.pem" 2> /dev/null
}
leaf() {
    openssl req -newkey rsa:2048 -nodes -subj "/CN=$1" -keyout "$WORK/$1.key" -out "$WORK/$1.csr" 2> /dev/null
    openssl x509 -req -days 30 -in "$WORK/$1.csr" -CA "$WORK/ca.pem" -CAkey "$WORK/ca.key" -CAcreateserial \
        -extfile <(printf '%s\n' "$2") -out "$WORK/$1.pem" 2> /dev/null
}
ca ca "TablePro Probe CA"
ca other "Another CA"
leaf server $'subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth'
leaf client 'extendedKeyUsage=clientAuth'

python3 -I "$HERE/http-driver-tls/server.py" "$WORK" &
SERVER=$!
for _ in $(seq 50); do [ -f "$WORK/ports" ] && break; sleep 0.1; done
[ -f "$WORK/ports" ] || { echo "The probe's server did not start." >&2; exit 3; }

swiftc -F "$PRODUCTS" -framework TableProPluginKit -Xlinker -rpath -Xlinker "$PRODUCTS" \
    -o "$WORK/probe" "$HERE/http-driver-tls/main.swift"
"$WORK/probe" "$PRODUCTS" "$WORK"
