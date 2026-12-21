#!/usr/bin/env bash
#
# Check the Dameng bridge's statement path against live DM8 servers, through the C ABI DamengConnection calls:
# binds of each kind, LOB reads and writes, server output, cancel, timeouts, streaming, statement handles, time
# zones, row and byte caps, errors and TLS.
#
# Usage:
#   scripts/probes/check-dameng-driver.sh host:port [host:port...]
#
# Needs Native/DamengBridge/lib/libdameng_bridge.a (scripts/build-dameng.sh arm64) and a C compiler. The user is
# SYSDBA unless DM_USER says otherwise, and needs the DBA role; the password comes from DM_PASSWORD. Every table,
# schema, type, procedure and user the check creates is named for the run (TABLEPRO_<5 hex digits>_*), and only those
# are dropped.
#
# TLS, against one more server whose dm.ini sets ENABLE_ENCRYPT (static, needs a restart):
#   DM_TLS=host:port         the server
#   DM_TLS_ENCRYPT=1|2       its ENABLE_ENCRYPT; default 1
#   DM_TLS_CA=ca.pem         a CA the server's certificate chains to. Without it the server is expected to use
#                            DM's SHA-1 sample certificate, which VERIFY_CA must refuse.
#   DM_TLS_OTHER_HOST=addr   another address of the server that its certificate does not name, for
#                            VERIFY_IDENTITY to refuse; default the address of the Mac's default route
#   DM_TLS_NAME=name         a DNS name the certificate carries that is not localhost, sent in place of
#                            DM_TLS_OTHER_HOST as a tunnel's server name; checked only with DM_TLS_CA
# Exits 0 when every check passes, 1 when one fails, and 3 when the check could not run.

set -uo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
ARCHIVE="$ROOT_DIR/Native/DamengBridge/lib/libdameng_bridge.a"
HEADER_DIR="$ROOT_DIR/Plugins/DamengDriverPlugin/CDameng"
USER_NAME="${DM_USER:-SYSDBA}"

if [[ $# -eq 0 && -z "${DM_TLS:-}" ]]; then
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
# As long as PROBE, which the C source spells out and substitutes, so lengths it compares stay right.
RUN_TAG="$(openssl rand -hex 3 | cut -c1-5 | tr 'a-f' 'A-F')"
if [[ ! "$RUN_TAG" =~ ^[0-9A-F]{5}$ ]]; then
    echo "could not name this run" >&2
    rm -rf "$WORK"
    exit 3
fi
DM_PROBE_LOGIN="TABLEPRO_${RUN_TAG}_U"
DM_PROBE_LOGIN_PASSWORD="Probe_$(openssl rand -hex 12)"
export DM_PASSWORD DM_PROBE_LOGIN DM_PROBE_LOGIN_PASSWORD
servers_run=()
cleanup() {
    if [[ -x "$WORK/dmcheck" ]]; then
        for server in "${servers_run[@]+"${servers_run[@]}"}"; do
            perl -e 'alarm 30; exec @ARGV' "$WORK/dmcheck" cleanup "${server%:*}" "${server##*:}" "$USER_NAME" \
                > /dev/null 2>&1
        done
    fi
    rm -rf "$WORK"
}
trap cleanup EXIT

cat > "$WORK/dmcheck.c" <<'C'
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "CDameng.h"

static const char *host, *user, *password, *probe_login, *probe_login_password;
static int port;
static int failures;

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

static void check(const char *label, bool ok, const char *format, ...) {
    printf("  %-5s %s", ok ? "ok" : "FAIL", label);
    if (format && *format) {
        va_list args;
        va_start(args, format);
        printf(ok ? " (" : "\n        ");
        vprintf(format, args);
        if (ok) printf(")");
        va_end(args);
    }
    printf("\n");
    fflush(stdout);
    if (!ok) failures++;
}

static char *error_text(TpDmError *error) {
    size_t length = 0;
    const uint8_t *message = error ? tp_dm_error_message(error, &length) : NULL;
    char *text = malloc(length + 64);
    snprintf(text, length + 64, "ERR %d %.*s", error ? tp_dm_error_code(error) : 0, (int)length,
             message ? (const char *)message : "");
    return text;
}

typedef struct {
    int language;
    int zone;
    int tls_mode;
    const char *host;
    const char *server_name;
    CFArrayRef anchors;
} Options;

static TpDmConnection *open_with(const char *name, const char *secret, Options options, TpDmError **error) {
    const char *target = options.host ? options.host : host;
    TpDmConnectOptions o = {
        .host = (const uint8_t *)target, .host_length = strlen(target), .port = (uint16_t)port,
        .username = (const uint8_t *)name, .username_length = strlen(name),
        .password = (const uint8_t *)secret, .password_length = strlen(secret),
        .connect_timeout_millis = 10000, .message_language = options.language,
        .session_time_zone_minutes = options.zone, .tls_mode = options.tls_mode,
        .tls_server_name = (const uint8_t *)options.server_name,
        .tls_server_name_length = options.server_name ? strlen(options.server_name) : 0,
        .tls_anchor_certificates = options.anchors,
    };
    *error = NULL;
    return tp_dm_connect(&o, error);
}

static TpDmConnection *open_session(Options options) {
    TpDmError *error = NULL;
    TpDmConnection *connection = open_with(user, password, options, &error);
    if (!connection) {
        char *text = error_text(error);
        printf("  could not connect: %s\n", text);
        exit(3);
    }
    return connection;
}

static Options english(void) { return (Options){ .language = TP_DM_LANGUAGE_ENGLISH, .tls_mode = TP_DM_TLS_PREFERRED }; }

static TpDmParam text_param(const char *value) {
    return (TpDmParam){ TP_DM_PARAM_TEXT, (const uint8_t *)value, strlen(value) };
}

static TpDmResult *run_limited(TpDmConnection *c, const char *sql, const TpDmParam *params, size_t count,
                               size_t cap, size_t byte_limit, uint32_t timeout, TpDmError **error) {
    *error = NULL;
    // As DamengConnection does when a statement starts: a cancel stays set until it is reset.
    tp_dm_cancel_reset(c);
    return tp_dm_execute(c, (const uint8_t *)sql, strlen(sql), params, count, cap, byte_limit, timeout, error);
}

static TpDmResult *run_params(TpDmConnection *c, const char *sql, const TpDmParam *params, size_t count,
                              size_t cap, uint32_t timeout, TpDmError **error) {
    return run_limited(c, sql, params, count, cap, 0, timeout, error);
}

// Text as is, bytes as 0x-hex, NULL as NULL; a long value as its length.
static char *cell(const TpDmResult *r, size_t row, size_t column) {
    size_t length = 0;
    int kind = tp_dm_result_cell_kind(r, row, column);
    if (kind == TP_DM_CELL_NULL) return strdup("NULL");
    if (kind < 0) return strdup("<none>");
    const uint8_t *bytes = tp_dm_result_cell_bytes(r, row, column, &length);
    if (kind == TP_DM_CELL_TEXT) {
        char *text = malloc(length + 1);
        memcpy(text, bytes, length);
        text[length] = 0;
        return text;
    }
    char *hex = malloc(length * 2 + 3);
    strcpy(hex, "0x");
    for (size_t i = 0; i < length; i++) sprintf(hex + 2 + i * 2, "%02X", bytes[i]);
    return hex;
}

// The first cell of the first row, "OK" for a statement without rows, or "ERR <code> <message>".
static char *scalar_params(TpDmConnection *c, const char *sql, const TpDmParam *params, size_t count) {
    TpDmError *error = NULL;
    TpDmResult *r = run_params(c, sql, params, count, 0, 60, &error);
    if (!r) {
        char *text = error_text(error);
        tp_dm_error_free(error);
        return text;
    }
    char *value = tp_dm_result_column_count(r) == 0 ? strdup("OK") : cell(r, 0, 0);
    tp_dm_result_free(r);
    return value;
}

static char *scalar(TpDmConnection *c, const char *sql) { return scalar_params(c, sql, NULL, 0); }

static void must(TpDmConnection *c, const char *sql) {
    char *value = scalar(c, sql);
    if (strncmp(value, "ERR", 3) == 0) {
        printf("  setup failed: %s: %s\n", sql, value);
        exit(3);
    }
    free(value);
}

static void quietly(TpDmConnection *c, const char *sql) { free(scalar(c, sql)); }

static bool same(char *value, const char *expected) {
    bool equal = strcmp(value, expected) == 0;
    return equal;
}

typedef struct {
    TpDmConnection *connection;
    useconds_t delay;
} CancelJob;

static void *cancel_later(void *argument) {
    CancelJob *job = argument;
    usleep(job->delay);
    tp_dm_cancel(job->connection);
    return NULL;
}

typedef struct {
    size_t calls;
    size_t rows;
    size_t first_columns;
    size_t largest;
    size_t stop_after;
} StreamState;

static bool on_batch(void *context, const TpDmResult *batch) {
    StreamState *state = context;
    if (state->calls == 0) state->first_columns = tp_dm_result_column_count(batch);
    state->calls++;
    size_t rows = tp_dm_result_row_count(batch);
    state->rows += rows;
    if (rows > state->largest) state->largest = rows;
    return state->stop_after == 0 || state->calls < state->stop_after;
}

static TpDmResult *run_stream(TpDmConnection *c, const char *sql, size_t batch_rows, StreamState *state,
                              TpDmError **error) {
    *error = NULL;
    tp_dm_cancel_reset(c);
    return tp_dm_stream(c, (const uint8_t *)sql, strlen(sql), NULL, 0, batch_rows, 1 << 20, 60, state, on_batch, error);
}

// An integer loop: one on CURRENT_TIMESTAMP grows dmserver by about 1.3 GB in 10 s (measured), which gets a
// 2 GB container killed.
static const char *busy_loop = "DECLARE i INT := 0; BEGIN WHILE i < 500000000 LOOP i := i + 1; END LOOP; END;";

static char *repeat(const char *unit, size_t count) {
    size_t length = strlen(unit);
    char *text = malloc(length * count + 1);
    for (size_t i = 0; i < count; i++) memcpy(text + i * length, unit, length);
    text[length * count] = 0;
    return text;
}

// Reading a LOB past 64 MiB fails, so a read that gets past the row before one never asked for it.
static void byte_bounds(TpDmConnection *c) {
    must(c, "CREATE TABLE TABLEPRO_PROBE_L (ID INT PRIMARY KEY, C CLOB, L BLOB)");
    char *text = repeat("中a한", 100000);
    size_t text_length = strlen(text), refused_length = ((size_t)64 << 20) + 1, wide_length = (size_t)600 << 10;
    unsigned char *bytes = malloc(refused_length);
    memset(bytes, 0xA5, refused_length);
    TpDmParam wide[] = { text_param(text), { TP_DM_PARAM_BYTES, bytes, wide_length } };
    TpDmParam refused = { TP_DM_PARAM_BYTES, bytes, refused_length };
    must(c, "INSERT INTO TABLEPRO_PROBE_L VALUES (1, 'short', NULL)");
    char *first = scalar_params(c, "INSERT INTO TABLEPRO_PROBE_L VALUES (2, ?, ?)", wide, 2);
    char *second = scalar_params(c, "INSERT INTO TABLEPRO_PROBE_L VALUES (3, NULL, ?)", &refused, 1);

    TpDmError *error = NULL;
    const char *query = "SELECT ID, C, L FROM TABLEPRO_PROBE_L ORDER BY ID";
    double started = now();
    TpDmResult *r = run_limited(c, query, NULL, 0, 0, 1000, 60, &error);
    double bounded = now() - started;
    size_t rows = r ? tp_dm_result_row_count(r) : 0, clob = 0, blob = 0;
    bool truncated = r && tp_dm_result_is_truncated(r);
    if (rows == 2) {
        tp_dm_result_cell_bytes(r, 1, 1, &clob);
        tp_dm_result_cell_bytes(r, 1, 2, &blob);
    }
    char *failure = r ? strdup("") : error_text(error);
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);
    char *next = scalar(c, "SELECT 1 FROM DUAL");
    check("a byte limit keeps the whole row that crosses it, skips the next row's LOB and keeps the session",
          same(first, "OK") && same(second, "OK") && rows == 2 && truncated && clob == text_length && blob == wide_length
              && same(next, "1"),
          "%zu rows in %.2f s, %zu and %zu bytes, truncated %d, next %s %s", rows, bounded, clob, blob, truncated, next,
          failure);

    r = run_params(c, query, NULL, 0, 0, 60, &error);
    next = scalar(c, "SELECT 1 FROM DUAL");
    check("without a limit the same read reaches that LOB and fails there, and the session stays usable",
          !r && error && !tp_dm_error_is_connection_lost(error) && same(next, "1"), "%s",
          r ? "read whole" : error_text(error));
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);

    size_t exact = 1 + 5 + 1 + text_length + wide_length;
    bool cut[2] = { false, false };
    size_t held[2] = { 0, 0 };
    for (size_t i = 0; i < 2; i++) {
        r = run_limited(c, "SELECT ID, C, L FROM TABLEPRO_PROBE_L WHERE ID < 3 ORDER BY ID", NULL, 0, 0, exact - i, 60, &error);
        held[i] = r ? tp_dm_result_row_count(r) : 0;
        cut[i] = r && tp_dm_result_is_truncated(r);
        if (r) tp_dm_result_free(r);
        if (error) tp_dm_error_free(error);
    }
    check("a result of exactly the limit is whole, and one byte over it is truncated",
          held[0] == 2 && !cut[0] && held[1] == 2 && cut[1], "%zu bytes", exact);

    must(c, "DELETE FROM TABLEPRO_PROBE_L WHERE ID = 3");
    must(c, "INSERT INTO TABLEPRO_PROBE_L SELECT 10 + LEVEL, NULL, (SELECT L FROM TABLEPRO_PROBE_L WHERE ID = 2) FROM DUAL "
            "CONNECT BY LEVEL <= 5");
    StreamState wide_rows = { 0 };
    r = run_stream(c, "SELECT ID, L FROM TABLEPRO_PROBE_L WHERE ID > 10", 2000, &wide_rows, &error);
    check("a stream of 600 KiB rows is cut at 1 MiB, not at its row count",
          r && wide_rows.calls == 3 && wide_rows.rows == 5 && wide_rows.largest == 2,
          "%zu rows in %zu calls, at most %zu a call %s", wide_rows.rows, wide_rows.calls, wide_rows.largest,
          r ? "" : error_text(error));
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);
    quietly(c, "DROP TABLE TABLEPRO_PROBE_L");
    free(bytes);
    free(text);
}

static void core(void) {
    TpDmConnection *c = open_session(english());
    char *flag = scalar(c, "SELECT UNICODE() FROM DUAL");
    const char *sample = strcmp(flag, "2") == 0 ? "안녕" : "你好";
    // Every character here is in GB18030, UTF-8 and EUC-KR.
    const char *mixed = "中a한";
    printf("%s:%d (UNICODE() = %s)\n", host, port, flag);

    TpDmError *error = NULL;
    TpDmConnection *refused = open_with(user, "Wrong_password1", english(), &error);
    check("a wrong password is refused at the encrypted login", !refused && error && tp_dm_error_code(error) == -2501,
          "%s", refused ? "connected" : error_text(error));
    if (error) tp_dm_error_free(error);

    must(c, "CREATE TABLE TABLEPRO_PROBE_T (ID INT PRIMARY KEY, V VARCHAR(32767), B VARBINARY(100), C CLOB, L BLOB, "
            "D DOUBLE, R REAL, DT DATE, TM TIME(6), TS TIMESTAMP(6), F BIT)");

    // READ COMMITTED: a second session does not see a row before its commit.
    TpDmConnection *other = open_session(english());
    must(c, "INSERT INTO TABLEPRO_PROBE_T (ID) VALUES (100)");
    tp_dm_begin(c, &error);
    must(c, "INSERT INTO TABLEPRO_PROBE_T (ID) VALUES (101)");
    char *seen = scalar(other, "SELECT COUNT(*) FROM TABLEPRO_PROBE_T");
    tp_dm_cancel_reset(c);
    tp_dm_rollback(c, &error);
    char *after = scalar(c, "SELECT COUNT(*) FROM TABLEPRO_PROBE_T");
    check("another session does not see an uncommitted row; ROLLBACK removes it", same(seen, "1") && same(after, "1"),
          "seen %s, after rollback %s", seen, after);

    // NULL, '' and empty bytes.
    TpDmParam empties[] = { { TP_DM_PARAM_NULL, NULL, 0 }, { TP_DM_PARAM_TEXT, NULL, 0 }, { TP_DM_PARAM_BYTES, NULL, 0 } };
    TpDmResult *r = run_params(c, "SELECT ?, ?, ? FROM DUAL", empties, 3, 0, 60, &error);
    size_t length = 99;
    bool kinds = r && tp_dm_result_cell_kind(r, 0, 0) == TP_DM_CELL_NULL && tp_dm_result_cell_kind(r, 0, 1) == TP_DM_CELL_TEXT
        && tp_dm_result_cell_kind(r, 0, 2) == TP_DM_CELL_BYTES;
    if (r) {
        tp_dm_result_cell_bytes(r, 0, 1, &length);
        tp_dm_result_free(r);
    }
    check("NULL binds as NULL, '' as empty text, empty bytes as empty bytes", kinds && length == 0, "");
    TpDmParam stored[] = { { TP_DM_PARAM_TEXT, NULL, 0 }, { TP_DM_PARAM_BYTES, NULL, 0 } };
    char *insert = scalar_params(c, "INSERT INTO TABLEPRO_PROBE_T (ID, V, B) VALUES (1, ?, ?)", stored, 2);
    char *nulls = scalar(c, "SELECT COUNT(*) FROM TABLEPRO_PROBE_T WHERE ID = 1 AND V IS NULL");
    char *lengths = scalar(c, "SELECT LENGTH(V) || '/' || LENGTH(B) FROM TABLEPRO_PROBE_T WHERE ID = 1");
    check("'' and empty bytes are stored as values, not NULL", same(insert, "OK") && same(nulls, "0"),
          "insert %s, NULL count %s, lengths %s", insert, nulls, lengths);

    // Text goes in the binary form of the type PREPARE describes, so neither the inexact text-to-DOUBLE
    // conversion nor the session's date format touches it.
    must(c, "ALTER SESSION SET NLS_DATE_FORMAT = 'DD/MM/YYYY'");
    TpDmParam values[] = {
        text_param("0.30000000000000004"), text_param("1.5"), text_param("2024-02-29"), text_param("10:11:12.5"),
        text_param("2024-02-29 23:59:59.123456"), text_param("true"),
    };
    insert = scalar_params(c, "INSERT INTO TABLEPRO_PROBE_T (ID, D, R, DT, TM, TS, F) VALUES (2, ?, ?, ?, ?, ?, ?)", values, 6);
    TpDmParam match[] = { text_param("2.5"), text_param("0.30000000000000004"), text_param("2024-02-29") };
    char *updated = scalar_params(c, "UPDATE TABLEPRO_PROBE_T SET R = ? WHERE D = ? AND DT = ?", match, 3);
    char *matched = scalar(c, "SELECT R FROM TABLEPRO_PROBE_T WHERE ID = 2");
    char *bit = scalar(c, "SELECT F FROM TABLEPRO_PROBE_T WHERE ID = 2");
    must(c, "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD'");
    check("a grid-style UPDATE finds its row by a DOUBLE and a DATE under another date format, and BIT takes true",
          same(updated, "OK") && same(matched, "2.5") && same(bit, "1"), "update %s, R %s, BIT %s", updated, matched, bit);
    must(c, "UPDATE TABLEPRO_PROBE_T SET R = 1.5 WHERE ID = 2");
    char *row = scalar(c, "SELECT D || ' ' || R || ' ' || DT || ' ' || TM || ' ' || TS FROM TABLEPRO_PROBE_T WHERE ID = 2");
    r = run_params(c, "SELECT D, R, DT, TM, TS FROM TABLEPRO_PROBE_T WHERE ID = 2", NULL, 0, 0, 60, &error);
    char *cells[5] = { 0 };
    for (int i = 0; i < 5; i++) cells[i] = r ? cell(r, 0, i) : strdup("<error>");
    if (r) tp_dm_result_free(r);
    check("DOUBLE, REAL, DATE, TIME and TIMESTAMP binds store exact values",
          same(insert, "OK") && same(cells[0], "0.30000000000000004") && same(cells[1], "1.5")
              && same(cells[2], "2024-02-29") && same(cells[3], "10:11:12.500") && same(cells[4], "2024-02-29 23:59:59.123456"),
          "%s | %s | %s | %s | %s (server text: %s)", cells[0], cells[1], cells[2], cells[3], cells[4], row);
    TpDmParam bad = text_param("not a number");
    error = NULL;
    r = run_params(c, "SELECT ? + 1 FROM DUAL", &bad, 1, 0, 60, &error);
    char *ping = scalar(c, "SELECT 1 FROM DUAL");
    check("text that does not parse as its parameter's type goes as text for the server to refuse",
          !r && error && tp_dm_error_code(error) < 0 && !tp_dm_error_is_connection_lost(error) && same(ping, "1"),
          "%s", r ? "accepted" : error_text(error));
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);

    // Values past the 65280-byte inline limit and the LOB threshold.
    char *long_text = repeat(mixed, 100000);
    unsigned char *blob = malloc(1048576);
    for (size_t i = 0; i < 1048576; i++) blob[i] = (unsigned char)(i % 251);
    TpDmParam lobs[] = { text_param(long_text), { TP_DM_PARAM_BYTES, blob, 1048576 } };
    double started = now();
    insert = scalar_params(c, "INSERT INTO TABLEPRO_PROBE_T (ID, C, L) VALUES (3, ?, ?)", lobs, 2);
    double written = now() - started;
    started = now();
    r = run_params(c, "SELECT C, L, LENGTH(C), DBMS_LOB.GETLENGTH(L) FROM TABLEPRO_PROBE_T WHERE ID = 3", NULL, 0, 0, 60, &error);
    double read = now() - started;
    bool clob_equal = false, blob_equal = false;
    char *server_lengths = strdup("?");
    if (r) {
        const uint8_t *bytes = tp_dm_result_cell_bytes(r, 0, 0, &length);
        clob_equal = tp_dm_result_cell_kind(r, 0, 0) == TP_DM_CELL_TEXT && length == strlen(long_text)
            && memcmp(bytes, long_text, length) == 0;
        bytes = tp_dm_result_cell_bytes(r, 0, 1, &length);
        blob_equal = tp_dm_result_cell_kind(r, 0, 1) == TP_DM_CELL_BYTES && length == 1048576 && memcmp(bytes, blob, length) == 0;
        free(server_lengths);
        char *a = cell(r, 0, 2), *b = cell(r, 0, 3);
        asprintf(&server_lengths, "%s chars, %s bytes", a, b);
        tp_dm_result_free(r);
    }
    check("a 300000-char mixed CLOB and a 1 MiB BLOB bind and read back unchanged", same(insert, "OK") && clob_equal && blob_equal,
          "insert %s, server %s, write %.2f s, read %.2f s", insert, server_lengths, written, read);
    // A long value goes as a LOB only to a CLOB or BLOB parameter: DM 8.1 refuses a CLOB bound to VARCHAR (-2201).
    char *mid = repeat("x", 20000);
    TpDmParam middle = text_param(mid);
    char *measured = scalar_params(c, "SELECT LENGTH(?) FROM DUAL", &middle, 1);
    char *update = scalar_params(c, "UPDATE TABLEPRO_PROBE_T SET V = ? WHERE ID = 3", &middle, 1);
    char *alive = scalar(c, "SELECT 1 FROM DUAL");
    check("20000 bytes of text go inline to a parameter that is not a LOB", same(measured, "20000") && same(alive, "1"),
          "LENGTH %s; VARCHAR(32767) column: %s", measured, update);
    char *over = repeat("y", 70000);
    TpDmParam over_param = text_param(over);
    error = NULL;
    r = run_params(c, "SELECT LENGTH(?) FROM DUAL", &over_param, 1, 0, 60, &error);
    alive = scalar(c, "SELECT 1 FROM DUAL");
    check("70000 bytes for a parameter that is not a LOB are refused before they are sent",
          !r && error && tp_dm_error_code(error) == 0 && !tp_dm_error_is_connection_lost(error) && same(alive, "1"),
          "%s", r ? "accepted" : error_text(error));
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);

    must(c, "INSERT INTO TABLEPRO_PROBE_T (ID, C, L) VALUES (4, 'short', HEXTORAW('010203'))");
    must(c, "INSERT INTO TABLEPRO_PROBE_T (ID, C, L) VALUES (5, EMPTY_CLOB(), EMPTY_BLOB())");
    must(c, "INSERT INTO TABLEPRO_PROBE_T (ID) VALUES (6)");
    r = run_params(c, "SELECT C, L FROM TABLEPRO_PROBE_T WHERE ID IN (4, 5, 6) ORDER BY ID", NULL, 0, 0, 60, &error);
    char *small[6] = { 0 };
    for (int i = 0; i < 6; i++) small[i] = r ? cell(r, i / 2, i % 2) : strdup("<error>");
    if (r) tp_dm_result_free(r);
    check("in-row LOBs read; empty LOBs read as empty, not NULL; NULL LOBs as NULL",
          same(small[0], "short") && same(small[1], "0x010203") && same(small[2], "") && same(small[3], "0x")
              && same(small[4], "NULL") && same(small[5], "NULL"),
          "%s | %s | '%s' | %s | %s | %s", small[0], small[1], small[2], small[3], small[4], small[5]);
    measured = scalar(c, "SELECT LENGTH(TO_CLOB(RPAD('a', 30000, 'b')) || TO_CLOB(RPAD('c', 30000, 'd')) || TO_CLOB(RPAD('e', 30000, 'f'))) FROM DUAL");
    r = run_params(c, "SELECT TO_CLOB(RPAD('a', 30000, 'b')) || TO_CLOB(RPAD('c', 30000, 'd')) || TO_CLOB(RPAD('e', 30000, 'f')) FROM DUAL",
                   NULL, 0, 0, 60, &error);
    length = 0;
    if (r) {
        tp_dm_result_cell_bytes(r, 0, 0, &length);
        tp_dm_result_free(r);
    }
    check("a 90000-char CLOB built in the query reads whole", length == 90000, "%zu chars, server says %s", length, measured);

    // Server output.
    quietly(c, "CALL SYS.DBMS_OUTPUT.ENABLE(NULL)");
    char *block;
    asprintf(&block, "BEGIN PRINT 'hello'; DBMS_OUTPUT.PUT_LINE('%s'); END;", sample);
    r = run_params(c, block, NULL, 0, 0, 60, &error);
    size_t lines = r ? tp_dm_result_output_line_count(r) : 0;
    char first[64] = "", second[64] = "";
    if (lines >= 2) {
        const uint8_t *line = tp_dm_result_output_line(r, 0, &length);
        snprintf(first, sizeof first, "%.*s", (int)length, line);
        line = tp_dm_result_output_line(r, 1, &length);
        snprintf(second, sizeof second, "%.*s", (int)length, line);
    }
    if (r) tp_dm_result_free(r);
    check("PRINT and DBMS_OUTPUT.PUT_LINE come back as output lines",
          lines == 2 && strcmp(first, "hello") == 0 && strcmp(second, sample) == 0, "%zu lines: %s / %s", lines, first, second);

    // Bare SET SCHEMA.
    char *original = scalar(c, "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM DUAL");
    char restore[512];
    size_t used = (size_t)snprintf(restore, sizeof restore, "SET SCHEMA \"");
    for (const char *p = original; *p && used + 3 < sizeof restore; p++) {
        if (*p == '"') restore[used++] = '"';
        restore[used++] = *p;
    }
    snprintf(restore + used, sizeof restore - used, "\"");
    must(c, "CREATE SCHEMA TABLEPRO_PROBE_S");
    char *set = scalar(c, "SET SCHEMA TABLEPRO_PROBE_S");
    char *current = scalar(c, "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM DUAL");
    must(c, restore);
    quietly(c, "DROP SCHEMA TABLEPRO_PROBE_S CASCADE");
    check("a bare SET SCHEMA switches the schema", same(set, "OK") && same(current, "TABLEPRO_PROBE_S"), "%s, now %s", set, current);

    // Procedure and block result sets.
    must(c, "CREATE OR REPLACE PROCEDURE TABLEPRO_PROBE_P AS BEGIN SELECT LEVEL FROM DUAL CONNECT BY LEVEL <= 5000; END;");
    r = run_params(c, "CALL TABLEPRO_PROBE_P", NULL, 0, 0, 60, &error);
    size_t rows = r ? tp_dm_result_row_count(r) : 0;
    char *last = r && rows ? cell(r, rows - 1, 0) : strdup("?");
    if (r) tp_dm_result_free(r);
    double block_started = now();
    char *null_block = scalar(c, "BEGIN NULL; END;");
    double block_time = now() - block_started;
    check("a procedure's result set comes back whole; an empty block returns at once",
          rows == 5000 && same(last, "5000") && same(null_block, "OK") && block_time < 1,
          "%zu rows, last %s, empty block %s in %.3f s", rows, last, null_block, block_time);
    r = run_params(c, "CREATE OR REPLACE PROCEDURE TABLEPRO_PROBE_BAD AS BEGIN SELECT X INTO Y; END;", NULL, 0, 0, 60, &error);
    int warning = r ? tp_dm_result_warning_code(r) : 0;
    if (r) tp_dm_result_free(r);
    quietly(c, "DROP PROCEDURE TABLEPRO_PROBE_BAD");
    quietly(c, "DROP PROCEDURE TABLEPRO_PROBE_P");
    check("a procedure created with compilation errors reports warning 125", warning == 125, "%d", warning);

    // An object-type column is refused by name, never read out of step.
    must(c, "CREATE OR REPLACE TYPE TABLEPRO_PROBE_OT AS OBJECT (A INT, B VARCHAR(10))");
    must(c, "CREATE TABLE TABLEPRO_PROBE_O (ID INT, O TABLEPRO_PROBE_OT, Z INT)");
    must(c, "INSERT INTO TABLEPRO_PROBE_O VALUES (1, TABLEPRO_PROBE_OT(5, 'xy'), 9)");
    error = NULL;
    r = run_params(c, "SELECT ID, O, Z FROM TABLEPRO_PROBE_O", NULL, 0, 0, 60, &error);
    char *plain_columns = scalar(c, "SELECT ID || '/' || Z FROM TABLEPRO_PROBE_O");
    length = 0;
    const uint8_t *object_message = error ? tp_dm_error_message(error, &length) : NULL;
    check("an object-type column fails cleanly by name; the session stays usable",
          !r && error && !tp_dm_error_is_connection_lost(error) && object_message
              && memmem(object_message, length, "TABLEPRO_PROBE_OT", 17) != NULL && same(plain_columns, "1/9"),
          "%.*s; other columns %s", (int)length, object_message ? (const char *)object_message : "", plain_columns);
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);
    quietly(c, "DROP TABLE TABLEPRO_PROBE_O");
    quietly(c, "DROP TYPE TABLEPRO_PROBE_OT");

    // SELECT .. FOR UPDATE in autocommit leaves no lock behind.
    must(c, "SELECT * FROM TABLEPRO_PROBE_T WHERE ID = 1 FOR UPDATE");
    started = now();
    update = scalar(other, "UPDATE TABLEPRO_PROBE_T SET V = 'z' WHERE ID = 1");
    double waited = now() - started;
    check("SELECT FOR UPDATE in autocommit releases its lock", same(update, "OK") && waited < 2, "%s in %.2f s", update, waited);

    // Errors keep their code, and their text in the server's sets.
    const char *expected[2] = { "第1 行附近出现错误:\n无效的表或视图名[없는표]", "Error in line: 1\nInvalid table or view name [없는표]" };
    for (int language = 0; language < 2; language++) {
        Options options = english();
        options.language = language;
        TpDmConnection *speaker = open_session(options);
        r = run_params(speaker, "SELECT * FROM 없는표", NULL, 0, 0, 60, &error);
        length = 0;
        const uint8_t *message = error ? tp_dm_error_message(error, &length) : NULL;
        bool ok = !r && error && tp_dm_error_code(error) == -2106 && length == strlen(expected[language])
            && memcmp(message, expected[language], length) == 0 && !tp_dm_error_is_connection_lost(error);
        check(language == 0 ? "a Chinese error keeps its code and text" : "an English error keeps its code and text", ok,
              "%.*s", (int)length, message ? (const char *)message : "");
        if (error) tp_dm_error_free(error);
        tp_dm_disconnect(speaker);
    }
    error = NULL;
    r = run_params(c, "SELECT 1 / (LEVEL - 20000) FROM DUAL CONNECT BY LEVEL <= 30000", NULL, 0, 0, 60, &error);
    ping = scalar(c, "SELECT 1 FROM DUAL");
    check("an error in a later FETCH keeps its code and leaves the session usable",
          !r && error && tp_dm_error_code(error) < 0 && !tp_dm_error_is_connection_lost(error) && same(ping, "1"),
          "%s", r ? "no error" : error_text(error));
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);

    // Cancel of a running UPDATE.
    must(c, "DELETE FROM TABLEPRO_PROBE_T");
    must(c, "INSERT INTO TABLEPRO_PROBE_T (ID) VALUES (1)");
    must(c, "INSERT INTO TABLEPRO_PROBE_T (ID) VALUES (2)");
    pthread_t thread;
    CancelJob job = { c, 1000000 };
    pthread_create(&thread, NULL, cancel_later, &job);
    started = now();
    r = run_params(c, "UPDATE TABLEPRO_PROBE_T SET ID = (SELECT COUNT(*) FROM SYSOBJECTS A, SYSOBJECTS B, SYSOBJECTS C "
                      "WHERE A.ID + B.ID + C.ID = TABLEPRO_PROBE_T.ID * 7 + 1)", NULL, 0, 0, 0, &error);
    double cancelled_after = now() - started;
    pthread_join(thread, NULL);
    char *ids = scalar(c, "SELECT LISTAGG(ID, ',') WITHIN GROUP (ORDER BY ID) FROM TABLEPRO_PROBE_T");
    check("cancelling a running UPDATE stops it and keeps the session",
          !r && error && tp_dm_error_is_cancellation(error) && !tp_dm_error_is_connection_lost(error)
              && tp_dm_error_code(error) == -6515 && same(ids, "1,2"),
          "%s after %.2f s, rows %s", r ? "finished" : error_text(error), cancelled_after, ids);
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);

    // The server's own timeout.
    started = now();
    r = run_params(c, busy_loop, NULL, 0, 0, 2, &error);
    double timed_after = now() - started;
    ping = scalar(c, "SELECT 1 FROM DUAL");
    check("a 2 s server timeout ends a busy loop and keeps the session",
          !r && error && tp_dm_error_is_timeout(error) && tp_dm_error_code(error) == -608
              && !tp_dm_error_is_connection_lost(error) && same(ping, "1"),
          "%s after %.2f s", r ? "finished" : error_text(error), timed_after);
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);

    // Streaming.
    StreamState state = { .stop_after = 3 };
    const char *query = "SELECT LEVEL FROM DUAL CONNECT BY LEVEL <= 30000";
    r = run_stream(c, query, 1000, &state, &error);
    uint64_t streamed = r ? tp_dm_result_rows_affected(r) : 0;
    if (r) tp_dm_result_free(r);
    ping = scalar(c, "SELECT 2 FROM DUAL");
    check("a stream stopped after 3 batches closes its cursor; the next statement runs",
          state.calls == 3 && state.rows == 3000 && state.first_columns == 1 && streamed == 3000 && same(ping, "2"),
          "%zu calls, %zu rows, %llu affected, next %s", state.calls, state.rows, (unsigned long long)streamed, ping);
    StreamState empty = { 0 };
    query = "SELECT ID FROM TABLEPRO_PROBE_T WHERE 1 = 0";
    r = run_stream(c, query, 1000, &empty, &error);
    if (r) tp_dm_result_free(r);
    check("an empty result streams one batch carrying its columns", empty.calls == 1 && empty.first_columns == 1 && empty.rows == 0,
          "%zu calls, %zu columns", empty.calls, empty.first_columns);
    StreamState whole = { 0 };
    query = "SELECT LEVEL FROM DUAL CONNECT BY LEVEL <= 30000";
    r = run_stream(c, query, 2000, &whole, &error);
    if (r) tp_dm_result_free(r);
    check("a whole stream delivers every row in full batches", whole.rows == 30000 && whole.calls == 15, "%zu rows in %zu calls",
          whole.rows, whole.calls);

    // One statement handle, whatever the statement count.
    char *before = scalar(c, "SELECT COUNT(*) FROM V$STMTS WHERE SESS_ID = SESSID()");
    for (int i = 0; i < 500; i++) {
        char number[16];
        snprintf(number, sizeof number, "%d", i);
        TpDmParam p = text_param(number);
        free(scalar_params(c, i % 2 ? "SELECT ? FROM DUAL" : "UPDATE TABLEPRO_PROBE_T SET V = ? WHERE ID = 1", &p, 1));
    }
    char *handles = scalar(c, "SELECT COUNT(*) FROM V$STMTS WHERE SESS_ID = SESSID()");
    check("500 statements leave the statement handle count unchanged", same(before, handles), "%s before, %s after", before, handles);

    // TIMESTAMP WITH LOCAL TIME ZONE reads in the session's zone; binds are session-local.
    must(c, "CREATE TABLE TABLEPRO_PROBE_Z (ID INT, T TIMESTAMP(3) WITH LOCAL TIME ZONE)");
    must(c, "INSERT INTO TABLEPRO_PROBE_Z VALUES (1, TIMESTAMP '2024-02-29 23:59:59.25')");
    Options india = english();
    india.zone = 330;
    TpDmConnection *zoned = open_session(india);
    char *there = scalar(zoned, "SELECT T FROM TABLEPRO_PROBE_Z WHERE ID = 1");
    char *here = scalar(c, "SELECT T FROM TABLEPRO_PROBE_Z WHERE ID = 1");
    TpDmParam local = text_param("2024-01-01 10:00:00");
    free(scalar_params(zoned, "INSERT INTO TABLEPRO_PROBE_Z VALUES (2, ?)", &local, 1));
    char *bound = scalar(c, "SELECT T FROM TABLEPRO_PROBE_Z WHERE ID = 2");
    must(zoned, "ALTER SESSION SET TIME_ZONE = '-05:00'");
    char *altered = scalar(zoned, "SELECT T FROM TABLEPRO_PROBE_Z WHERE ID = 1");
    check("TIMESTAMP WITH LOCAL TIME ZONE reads in the session's zone",
          same(here, "2024-02-29 23:59:59.250") && same(there, "2024-03-01 05:29:59.250") && same(bound, "2024-01-01 04:30:00")
              && same(altered, "2024-02-29 18:59:59.250"),
          "+00:00 %s, +05:30 %s, bound at +05:30 %s, after ALTER to -05:00 %s", here, there, bound, altered);
    tp_dm_disconnect(zoned);
    quietly(c, "DROP TABLE TABLEPRO_PROBE_Z");

    // row_cap stops the server.
    started = now();
    r = run_params(c, "SELECT A.ID FROM SYSOBJECTS A, SYSOBJECTS B, SYSOBJECTS C", NULL, 0, 10, 60, &error);
    double capped = now() - started;
    rows = r ? tp_dm_result_row_count(r) : 0;
    bool truncated = r && tp_dm_result_is_truncated(r);
    if (r) tp_dm_result_free(r);
    check("row_cap 10 on a three-way SYSOBJECTS cross join returns 10 rows at once, marked truncated", rows == 10 && truncated && capped < 2,
          "%zu rows in %.2f s", rows, capped);
    byte_bounds(c);

    // A user without the DBA role cannot cancel from a second session; the connection closes instead.
    char sql[256];
    snprintf(sql, sizeof sql, "CREATE USER %s IDENTIFIED BY \"%s\"", probe_login, probe_login_password);
    must(c, sql);
    snprintf(sql, sizeof sql, "GRANT CREATE SESSION TO %s", probe_login);
    must(c, sql);
    snprintf(sql, sizeof sql, "GRANT RESOURCE TO %s", probe_login);
    must(c, sql);
    TpDmConnection *plain = open_with(probe_login, probe_login_password, english(), &error);
    if (plain) {
        CancelJob plain_job = { plain, 500000 };
        pthread_create(&thread, NULL, cancel_later, &plain_job);
        started = now();
        r = run_params(plain, busy_loop, NULL, 0, 0, 0, &error);
        double ended = now() - started;
        pthread_join(thread, NULL);
        char *next = scalar(plain, "SELECT 1 FROM DUAL");
        check("a non-DBA cancel closes the connection and says so",
              !r && error && tp_dm_error_is_cancellation(error) && tp_dm_error_is_connection_lost(error) && strncmp(next, "ERR", 3) == 0,
              "%s after %.2f s", r ? "finished" : error_text(error), ended);
        if (r) tp_dm_result_free(r);
        if (error) tp_dm_error_free(error);
        tp_dm_disconnect(plain);
    } else {
        check("a non-DBA cancel closes the connection and says so", false, "login failed: %s", error_text(error));
    }
    snprintf(sql, sizeof sql, "DROP USER %s CASCADE", probe_login);
    quietly(c, sql);

    // A Stop that lands while the caller prepares a statement stops it before it is sent.
    must(c, "CREATE TABLE TABLEPRO_PROBE_CX (A INT)");
    tp_dm_cancel(c);
    const char *insert_one = "INSERT INTO TABLEPRO_PROBE_CX VALUES (1)";
    error = NULL;
    r = tp_dm_execute(c, (const uint8_t *)insert_one, strlen(insert_one), NULL, 0, 0, 0, 60, &error);
    bool stopped_before = !r && error && tp_dm_error_is_cancellation(error) && !tp_dm_error_is_connection_lost(error);
    if (r) tp_dm_result_free(r);
    if (error) tp_dm_error_free(error);
    char *landed = scalar(c, "SELECT COUNT(*) FROM TABLEPRO_PROBE_CX");
    check("a cancel set before a statement is sent stops it there, and a reset lets the next one run",
          stopped_before && same(landed, "0"), "stopped %d, rows %s", stopped_before, landed);
    quietly(c, "DROP TABLE TABLEPRO_PROBE_CX");

    tp_dm_cancel_reset(c);
    bool pinged = tp_dm_ping(c, &error);
    check("ping", pinged, "");
    quietly(c, "DROP TABLE TABLEPRO_PROBE_T");
    started = now();
    tp_dm_disconnect(other);
    tp_dm_disconnect(c);
    check("disconnect returns at once", now() - started < 1, "%.3f s", now() - started);
}

static CFArrayRef load_anchor(const char *path) {
    FILE *file = fopen(path, "rb");
    if (!file) return NULL;
    unsigned char buffer[16384];
    size_t length = fread(buffer, 1, sizeof buffer, file);
    fclose(file);
    CFDataRef data = CFDataCreate(NULL, buffer, (CFIndex)length);
    SecCertificateRef certificate = SecCertificateCreateWithData(NULL, data);
    CFRelease(data);
    if (!certificate) return NULL;
    CFArrayRef anchors = CFArrayCreate(NULL, (const void **)&certificate, 1, &kCFTypeArrayCallBacks);
    CFRelease(certificate);
    return anchors;
}

static void expect_refusal(const char *label, Options options, int refusal) {
    TpDmError *error = NULL;
    TpDmConnection *connection = open_with(user, password, options, &error);
    int actual = error ? tp_dm_error_tls_refusal(error) : -1;
    size_t length = 0;
    const uint8_t *message = error ? tp_dm_error_message(error, &length) : NULL;
    check(label, !connection && actual == refusal, "refusal %d: %.*s", actual, (int)length, message ? (const char *)message : "");
    if (connection) tp_dm_disconnect(connection);
    if (error) tp_dm_error_free(error);
}

static void expect_session(const char *label, Options options) {
    TpDmError *error = NULL;
    TpDmConnection *connection = open_with(user, password, options, &error);
    char *value = connection ? scalar(connection, "SELECT USER FROM DUAL") : error_text(error);
    check(label, connection && same(value, user), "%s", value);
    if (connection) tp_dm_disconnect(connection);
    if (error) tp_dm_error_free(error);
}

static void plain_server(void) {
    Options options = english();
    options.tls_mode = TP_DM_TLS_DISABLED;
    TpDmError *error = NULL;
    TpDmConnection *probe = open_with(user, password, options, &error);
    if (probe) tp_dm_disconnect(probe);
    bool has_tls = error && tp_dm_error_tls_refusal(error) == TP_DM_TLS_REFUSAL_SERVER_REQUIRES_TLS;
    if (error) tp_dm_error_free(error);
    if (has_tls) {
        printf("%s:%d uses TLS: run it as DM_TLS for the TLS checks\n", host, port);
        return;
    }
    printf("%s:%d TLS modes against a server without TLS\n", host, port);
    expect_session("DISABLED connects in plaintext", options);
    options.tls_mode = TP_DM_TLS_REQUIRED;
    expect_refusal("REQUIRED refuses a server without TLS", options, TP_DM_TLS_REFUSAL_SERVER_HAS_NO_TLS);
}

static void tls_server(int encrypt, const char *ca_path, const char *other_host, const char *tunnel_name) {
    printf("%s:%d TLS, ENABLE_ENCRYPT=%d, %s\n", host, port, encrypt, ca_path ? "own CA" : "DM's sample certificate");
    Options options = english();
    options.tls_mode = TP_DM_TLS_DISABLED;
    expect_refusal("DISABLED refuses a server that requires TLS", options, TP_DM_TLS_REFUSAL_SERVER_REQUIRES_TLS);
    options.tls_mode = TP_DM_TLS_PREFERRED;
    expect_session(encrypt == 2 ? "PREFERRED does the handshake, then logs in in plaintext" : "PREFERRED logs in over TLS", options);
    if (encrypt == 2) {
        options.tls_mode = TP_DM_TLS_REQUIRED;
        expect_refusal("REQUIRED refuses a server that encrypts only the login", options, TP_DM_TLS_REFUSAL_AUTHENTICATION_ONLY);
        return;
    }
    options.tls_mode = TP_DM_TLS_REQUIRED;
    expect_session("REQUIRED logs in over TLS without checking the certificate", options);

    // The side session that cancels runs over TLS too.
    options.tls_mode = TP_DM_TLS_REQUIRED;
    TpDmConnection *c = open_session(options);
    pthread_t thread;
    CancelJob job = { c, 500000 };
    pthread_create(&thread, NULL, cancel_later, &job);
    TpDmError *error = NULL;
    double started = now();
    TpDmResult *r = run_params(c, busy_loop, NULL, 0, 0, 0, &error);
    double ended = now() - started;
    pthread_join(thread, NULL);
    char *next = scalar(c, "SELECT 1 FROM DUAL");
    check("cancel over TLS keeps the session", !r && error && tp_dm_error_is_cancellation(error)
          && !tp_dm_error_is_connection_lost(error) && same(next, "1"), "%s after %.2f s", r ? "finished" : error_text(error), ended);
    tp_dm_disconnect(c);

    if (!ca_path) {
        options.tls_mode = TP_DM_TLS_VERIFY_CA;
        expect_refusal("VERIFY_CA refuses DM's SHA-1 sample certificate", options, TP_DM_TLS_REFUSAL_CERTIFICATE);
        return;
    }
    CFArrayRef anchors = load_anchor(ca_path);
    if (!anchors) {
        check("load the CA", false, "%s", ca_path);
        return;
    }
    options.tls_mode = TP_DM_TLS_VERIFY_CA;
    expect_refusal("VERIFY_CA without the CA refuses the certificate", options, TP_DM_TLS_REFUSAL_CERTIFICATE);
    options.anchors = anchors;
    expect_session("VERIFY_CA with the CA logs in", options);
    options.tls_mode = TP_DM_TLS_VERIFY_IDENTITY;
    expect_session("VERIFY_IDENTITY to 127.0.0.1 logs in", options);
    options.host = "localhost";
    expect_session("VERIFY_IDENTITY to localhost logs in", options);
    if (other_host && *other_host) {
        options.host = other_host;
        expect_refusal("VERIFY_IDENTITY to an address the certificate does not name is refused", options, TP_DM_TLS_REFUSAL_CERTIFICATE);
        options.tls_mode = TP_DM_TLS_VERIFY_CA;
        expect_session("VERIFY_CA to that address logs in", options);
        if (tunnel_name && *tunnel_name) {
            // A tunnel dials a forward on this Mac; the certificate is checked against the server behind it.
            options.tls_mode = TP_DM_TLS_VERIFY_IDENTITY;
            options.server_name = tunnel_name;
            expect_session("VERIFY_IDENTITY with the server name the certificate carries logs in", options);
            options.server_name = "not-this-server.invalid";
            expect_refusal("VERIFY_IDENTITY with a server name the certificate lacks is refused", options,
                           TP_DM_TLS_REFUSAL_CERTIFICATE);
        }
    }
    CFRelease(anchors);
}

// The run's names must be free before it creates anything, or its cleanup could drop what another run or the
// server's owner made. `_` in the pattern matches any one character, which only widens the check.
static bool names_free(void) {
    TpDmConnection *c = open_session(english());
    char sql[256];
    snprintf(sql, sizeof sql, "SELECT COUNT(*) FROM SYS.ALL_USERS WHERE USERNAME = '%s'", probe_login);
    char *users = scalar(c, sql);
    char *objects = scalar(c, "SELECT COUNT(*) FROM SYS.ALL_OBJECTS WHERE OBJECT_NAME LIKE 'TABLEPRO_PROBE_%'");
    bool free_names = same(users, "0") && same(objects, "0");
    if (!free_names) fprintf(stderr, "%s:%d already has names of this run (users %s, objects %s)\n", host, port, users,
                             objects);
    tp_dm_disconnect(c);
    return free_names;
}

// What a failed run left behind: only names of this run, which `names_free` found unused before it started.
static void drop_probe_objects(void) {
    TpDmConnection *c = open_session(english());
    char sql[256];
    snprintf(sql, sizeof sql, "DROP USER IF EXISTS %s CASCADE", probe_login);
    quietly(c, sql);
    const char *drops[] = {
        "DROP SCHEMA TABLEPRO_PROBE_S CASCADE", "DROP TABLE TABLEPRO_PROBE_T", "DROP TABLE TABLEPRO_PROBE_O",
        "DROP TYPE TABLEPRO_PROBE_OT", "DROP TABLE TABLEPRO_PROBE_Z", "DROP TABLE TABLEPRO_PROBE_CX",
        "DROP TABLE TABLEPRO_PROBE_L", "DROP PROCEDURE TABLEPRO_PROBE_P", "DROP PROCEDURE TABLEPRO_PROBE_BAD",
    };
    for (size_t i = 0; i < sizeof drops / sizeof *drops; i++) quietly(c, drops[i]);
    tp_dm_disconnect(c);
}

// Secrets come from the environment: an argument shows in ps to every user on the Mac.
int main(int argc, char **argv) {
    password = getenv("DM_PASSWORD");
    probe_login = getenv("DM_PROBE_LOGIN");
    probe_login_password = getenv("DM_PROBE_LOGIN_PASSWORD");
    if (argc < 5 || !password || !probe_login || !probe_login_password) return 3;
    host = argv[2];
    port = atoi(argv[3]);
    user = argv[4];
    if (strcmp(argv[1], "core") == 0) {
        core();
        plain_server();
    } else if (strcmp(argv[1], "claim") == 0) {
        return names_free() ? 0 : 3;
    } else if (strcmp(argv[1], "cleanup") == 0) {
        drop_probe_objects();
    } else if (strcmp(argv[1], "tls") == 0 && argc >= 6) {
        tls_server(atoi(argv[5]), argc > 6 && *argv[6] ? argv[6] : NULL, argc > 7 ? argv[7] : NULL,
                   argc > 8 ? argv[8] : NULL);
    } else {
        return 3;
    }
    return failures ? 1 : 0;
}
C
sed -i '' "s/TABLEPRO_PROBE_/TABLEPRO_${RUN_TAG}_/g" "$WORK/dmcheck.c"
if grep -q "TABLEPRO_PROBE_" "$WORK/dmcheck.c" || ! grep -q "TABLEPRO_${RUN_TAG}_" "$WORK/dmcheck.c"; then
    echo "could not name this run's objects" >&2
    exit 3
fi

if ! cc -O1 -Wall -Wno-unused-variable -I "$HEADER_DIR" -o "$WORK/dmcheck" "$WORK/dmcheck.c" "$ARCHIVE" \
    -framework Security -framework CoreFoundation 2> "$WORK/cc.log"; then
    cat "$WORK/cc.log" >&2
    exit 3
fi

status=0
record() {
    local code="$1"
    if [[ $code -eq 3 ]]; then
        exit 3
    elif [[ $code -ne 0 ]]; then
        status=1
    fi
}

# Each server's run is capped at 600 seconds so a stalled server cannot hold the probe.
for server in "$@"; do
    perl -e 'alarm 60; exec @ARGV' "$WORK/dmcheck" claim "${server%:*}" "${server##*:}" "$USER_NAME" || exit 3
    servers_run+=("$server")
    perl -e 'alarm 600; exec @ARGV' "$WORK/dmcheck" core "${server%:*}" "${server##*:}" "$USER_NAME"
    record $?
done

if [[ -n "${DM_TLS:-}" ]]; then
    der=""
    if [[ -n "${DM_TLS_CA:-}" ]]; then
        der="$WORK/ca.der"
        openssl x509 -in "$DM_TLS_CA" -outform der -out "$der" || exit 3
    fi
    other="${DM_TLS_OTHER_HOST:-$(ipconfig getifaddr "$(route -n get default 2>/dev/null | awk '/interface:/ {print $2}')" 2>/dev/null)}"
    perl -e 'alarm 300; exec @ARGV' "$WORK/dmcheck" tls "${DM_TLS%:*}" "${DM_TLS##*:}" "$USER_NAME" \
        "${DM_TLS_ENCRYPT:-1}" "$der" "$other" "${DM_TLS_NAME:-}"
    record $?
fi

if [[ $status -ne 0 ]]; then
    echo "some checks failed"
fi
exit $status
