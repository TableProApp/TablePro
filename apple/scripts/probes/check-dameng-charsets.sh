#!/usr/bin/env bash
#
# Check that the Dameng bridge writes and reads text in the database's own character set, and reads each
# column type by its wire type code.
#
# A DM8 database parses statement text in the character set it was initialised with (CHARSET 0 GB18030, the
# installer default, 1 UTF-8, 2 EUC-KR), and SELECT UNICODE() reports which. A column descriptor's type name is
# the type as the DDL spelled it (NCHAR, CHARACTER VARYING, LONGVARCHAR, NUMBER, IMAGE, BYTE), so only its type
# code says how the value is encoded. This drives the bridge's C ABI, the one DamengConnection calls, against one
# server per argument: it writes a non-ASCII literal, reads the stored bytes back with RAWTOHEX, and reads one
# value of each type that used to come back as raw bytes, NULL or a wrong number.
#
# Usage:
#   scripts/probes/check-dameng-charsets.sh host:port [host:port...]
#
# Needs Native/DamengBridge/lib/libdameng_bridge.a (scripts/build-dameng.sh arm64) and a C compiler. The user is
# SYSDBA unless DM_USER says otherwise; the password comes from DM_PASSWORD. A throwaway server per character set,
# from an unofficial image that runs under Rosetta:
#   docker run -d --platform linux/amd64 --memory 2g -p 52362:5236 -e PAGE_SIZE=16 -e CHARSET=0 \
#     -e LENGTH_IN_CHAR=1 -e CASE_SENSITIVE=1 -e SYSDBA_PWD="$DM_PASSWORD" sizx/dm8:latest
# Exits 0 when every server behaves as the driver expects, 1 when one does not, and 3 when the check could not run.

set -uo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
ARCHIVE="$ROOT_DIR/Native/DamengBridge/lib/libdameng_bridge.a"
HEADER_DIR="$ROOT_DIR/Plugins/DamengDriverPlugin/CDameng"
TABLE="TABLEPRO_PROBE_CHARSETS"
USER_NAME="${DM_USER:-SYSDBA}"

if [[ $# -eq 0 ]]; then
    echo "usage: $0 host:port [host:port...]" >&2
    exit 3
fi
if [[ -z "${DM_PASSWORD:-}" ]]; then
    echo "DM_PASSWORD is not set" >&2
    exit 3
fi
if [[ ! -f "$ARCHIVE" ]]; then
    echo "missing $ARCHIVE: run scripts/build-dameng.sh arm64" >&2
    exit 3
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# Runs each line of stdin as one statement and prints each row as its cells joined by " | ": text as is, bytes
# as 0x-hex, NULL as NULL, and a failed statement as "ERR <message>".
cat > "$WORK/dmq.c" <<'C'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "CDameng.h"

static void print_error(TpDmError *error) {
    size_t length = 0;
    const uint8_t *message = error ? tp_dm_error_message(error, &length) : NULL;
    printf("ERR %.*s\n", (int)length, message ? (const char *)message : "");
    if (error) tp_dm_error_free(error);
}

int main(int argc, char **argv) {
    if (argc != 5) return 3;
    TpDmError *error = NULL;
    TpDmConnectOptions options = {
        .host = (const uint8_t *)argv[1], .host_length = strlen(argv[1]), .port = (uint16_t)atoi(argv[2]),
        .username = (const uint8_t *)argv[3], .username_length = strlen(argv[3]),
        .password = (const uint8_t *)argv[4], .password_length = strlen(argv[4]),
        .connect_timeout_millis = 10000, .message_language = TP_DM_LANGUAGE_ENGLISH,
        .tls_mode = TP_DM_TLS_PREFERRED,
    };
    TpDmConnection *connection = tp_dm_connect(&options, &error);
    if (!connection) {
        print_error(error);
        return 3;
    }
    char *line = NULL;
    size_t capacity = 0;
    ssize_t read;
    while ((read = getline(&line, &capacity, stdin)) > 0) {
        if (line[read - 1] == '\n') line[--read] = '\0';
        if (read == 0) continue;
        error = NULL;
        TpDmResult *result = tp_dm_execute(connection, (const uint8_t *)line, (size_t)read, NULL, 0, 0, 0, 30, &error);
        if (!result) {
            print_error(error);
            continue;
        }
        size_t columns = tp_dm_result_column_count(result);
        for (size_t row = 0; row < tp_dm_result_row_count(result); row++) {
            for (size_t column = 0; column < columns; column++) {
                if (column > 0) printf(" | ");
                size_t length = 0;
                switch (tp_dm_result_cell_kind(result, row, column)) {
                case 0:
                    printf("NULL");
                    break;
                case 1: {
                    const uint8_t *bytes = tp_dm_result_cell_bytes(result, row, column, &length);
                    printf("%.*s", (int)length, (const char *)bytes);
                    break;
                }
                default: {
                    const uint8_t *bytes = tp_dm_result_cell_bytes(result, row, column, &length);
                    printf("0x");
                    for (size_t i = 0; i < length; i++) printf("%02X", bytes[i]);
                }
                }
            }
            printf("\n");
        }
        tp_dm_result_free(result);
    }
    free(line);
    tp_dm_disconnect(connection);
    return 0;
}
C

if ! cc -O1 -I "$HEADER_DIR" -o "$WORK/dmq" "$WORK/dmq.c" "$ARCHIVE" \
    -framework Security -framework CoreFoundation 2> "$WORK/cc.log"; then
    cat "$WORK/cc.log" >&2
    exit 3
fi

# One process per batch, capped at 120 seconds so a stalled server cannot hold the probe.
run() {
    perl -e 'alarm 120; exec @ARGV' "$WORK/dmq" "$HOST" "$PORT" "$USER_NAME" "$DM_PASSWORD"
}

failures=0
expect() {
    local label="$1" expected="$2" actual="$3"
    if [[ "$actual" == "$expected" ]]; then
        echo "  ok    $label"
    else
        echo "  FAIL  $label"
        echo "        expected: $expected"
        echo "        actual:   $actual"
        failures=$((failures + 1))
    fi
}

for server in "$@"; do
    HOST="${server%:*}"
    PORT="${server##*:}"
    flag="$(echo "SELECT UNICODE() FROM DUAL" | run)"
    case "$flag" in
        0) charset="GB18030"; sample="你好"; stored="C4E3BAC3" ;;
        1) charset="UTF-8"; sample="你好"; stored="E4BDA0E5A5BD" ;;
        2) charset="EUC-KR"; sample="안녕"; stored="BEC8B3E7" ;;
        *)
            echo "$server: could not read the character set: $flag" >&2
            exit 3
            ;;
    esac
    echo "$server ($charset)"
    long_text="$(printf 'a%.0s' $(seq 1 130))"

    output="$(run <<SQL
DROP TABLE IF EXISTS $TABLE
CREATE TABLE $TABLE (ID INT PRIMARY KEY, A NCHAR(10), B CHARACTER VARYING(20), C LONGVARCHAR, D TEXT, N NUMBER(10,2), F FLOAT, R REAL, Y BYTE, I IMAGE, TZ DATETIME WITH TIME ZONE, TT TIME WITH TIME ZONE, IV INTERVAL DAY TO SECOND, T9 TIMESTAMP(9), K CHAR(7))
INSERT INTO $TABLE VALUES (1, '$sample', '$sample', '$sample', '$long_text', 3.14, 1.5, 1.5, -5, HEXTORAW('ABCD'), TIMESTAMP '2024-05-06 12:34:56.5 -05:30', TIME '12:34:56.789 -05:30', INTERVAL '-1 02:03:04.5' DAY TO SECOND, TIMESTAMP '2024-05-06 12:34:56.123456789', 'ab')
SELECT RAWTOHEX(UTL_RAW.CAST_TO_RAW(B)) FROM $TABLE
SELECT '$sample' FROM DUAL
SELECT COUNT(*) FROM $TABLE WHERE B = '$sample'
SELECT A, K, B, C, D FROM $TABLE
SELECT N, F, R, Y, I FROM $TABLE
SELECT TZ, TT, IV, T9 FROM $TABLE
SELECT '😀' FROM DUAL
SELECT 1 FROM DUAL
DROP TABLE $TABLE
SQL
)"
    if grep -q '^ERR' <<< "$(sed -n 1,3p <<< "$output")"; then
        echo "$server: could not set up the table: $(sed -n 1,3p <<< "$output")" >&2
        exit 3
    fi
    lines=()
    while IFS= read -r line; do lines+=("$line"); done <<< "$output"

    expect "a literal is stored in the database's set" "$stored" "${lines[0]}"
    expect "a literal reads back unchanged" "$sample" "${lines[1]}"
    expect "a literal matches the stored value" "1" "${lines[2]}"
    # CHAR pads with spaces to its length in bytes; DM sends CHAR(1..7) and CHAR(8+) as different wire types.
    padded="$sample$(printf '%*s' $((10 - ${#stored} / 2)) '')"
    expect "NCHAR(10), CHAR(7), CHARACTER VARYING, LONGVARCHAR, 130-byte TEXT read as text" \
        "$padded | ab      | $sample | $sample | $long_text" "${lines[3]}"
    expect "NUMBER, FLOAT, REAL, BYTE, IMAGE read by wire type" "3.14 | 1.5 | 1.5 | -5 | 0xABCD" "${lines[4]}"
    expect "time zones and intervals read as DM writes them" \
        "2024-05-06 12:34:56.500 -05:30 | 12:34:57 -05:30 | INTERVAL -'1 2:3:4.500000' DAY(2) TO SECOND(6) | 2024-05-06 12:34:56.123456" \
        "${lines[5]}"
    if [[ "$charset" == "EUC-KR" ]]; then
        expect "a character the set lacks is refused before sending" \
            "ERR the character '😀' (U+1F600) cannot be stored in this database's EUC-KR character set" "${lines[6]}"
    else
        expect "a character outside the BMP round-trips" "😀" "${lines[6]}"
    fi
    expect "the connection still works afterwards" "1" "${lines[7]}"
done

if [[ $failures -gt 0 ]]; then
    echo "$failures check(s) failed"
    exit 1
fi
echo "every check passed"
