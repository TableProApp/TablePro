#!/usr/bin/env bash
#
# Check five answers FreeTDS db-lib gives the SQL Server driver, through the shipped Libs/libsybdb.a and the
# stub headers in Plugins/MSSQLDriverPlugin/CFreeTDS that the driver compiles against:
#
#   - dbdatlen is 0 for a NULL and for an empty varchar, nvarchar, nvarchar(max), text, varbinary or image
#     alike. Only dbdata tells them apart: NULL for a NULL, a pointer for an empty value. Reading length 0 as
#     NULL showed every empty value as NULL, so a save to a table without a primary key matched it with IS NULL
#     and wrote nothing (#3302). FreeTDSConnection.readRow tests dbdata == nil instead.
#   - A char or varchar cell arrives in UTF-8 whatever its column's collation: Japanese, Chinese, Korean, Thai,
#     Vietnamese, every Windows code page from 1250 to 1258, the SQL collations on 437 and 850, and UTF-8. A
#     FreeTDS built without iconv read all but 1252 and UTF-8 as ISO-8859-1, which the grid showed as mojibake
#     and C1 control characters (build-freetds.sh). A byte the code page leaves undefined, or a lead byte a value
#     ends on, reads as U+FFFD, so a save never finds a row by it (patches/freetds/freetds-replacement-character.patch).
#     Code page 936 reads as SQL Server reads it, 0x80 as the euro sign, and so do the few 936, 949 and 874 sequences
#     the system converter reads as another character (patches/freetds/freetds-server-code-pages.patch). In 932,
#     936, 949 and 950 a lead byte and the byte after it that the converter refuses are one U+FFFD, as the server
#     reads them as one character, also when a read or a PLP chunk ends between them.
#   - dbvarianttype names the type of the value a sql_variant holds, -1 for a NULL, and dbdata gives that value as a
#     column of that type holds it, a value after a text one included (patches/freetds/freetds-variant-type.patch).
#   - dbconvert writes a datetimeoffset as its local wall clock with no offset. dbanydatecrack returns the
#     offset in tzone, in minutes. It is read here through the stub's DBDATEREC2, so a layout that differs from
#     the library's fails the check.
#   - Inside sp_executesql under SET NOCOUNT ON, a write's DONEINPROC carries no count and dbcount answers -1,
#     so a save could not tell a write that matched no row from one that did. The statement generator prefixes
#     a keyless UPDATE or DELETE with SET NOCOUNT OFF. The SET's own DONEINPROC carries no count either, and
#     dbcount still answers the write's 1.
#
# No SQL Server or Docker: freetds-cell-reading/fake_tds.py plays a TDS 7.4 server that sends those token
# streams, and freetds-cell-reading/reader.c reads them the way the driver does. Run it after a FreeTDS bump
# or a change to the stub headers.
#
# Usage:
#   scripts/probes/check-freetds-cell-reading.sh
#
# Exits 0 when every answer matches, 1 when one differs, 3 when it cannot run.

set -uo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
HELPERS="$ROOT/scripts/probes/freetds-cell-reading"
HEADERS="$ROOT/Plugins/MSSQLDriverPlugin/CFreeTDS/include"
DYLIBS="$ROOT/Libs/dylibs"
WORK="$(mktemp -d)"
SERVER_PID=""
trap '[ -z "$SERVER_PID" ] || { kill "$SERVER_PID"; wait "$SERVER_PID"; } 2> /dev/null; rm -rf "$WORK"' EXIT

cannot_run() {
    echo "$1" >&2
    exit 3
}

command -v python3 > /dev/null 2>&1 || cannot_run "no python3"
command -v cc > /dev/null 2>&1 || cannot_run "no cc"

LIB=""
for candidate in "$ROOT/Libs/libsybdb.a" "$ROOT/Libs/libsybdb_$(uname -m).a"; do
    if [ -f "$candidate" ]; then
        LIB="$candidate"
        break
    fi
done
[ -n "$LIB" ] || cannot_run "not found: Libs/libsybdb.a (run scripts/download-libs.sh)"
for dylib in libssl.3.dylib libcrypto.3.dylib; do
    [ -f "$DYLIBS/$dylib" ] || cannot_run "not found: Libs/dylibs/$dylib (run scripts/download-libs.sh)"
done

# The MSSQLDriver target's link line in project.yml.
if ! cc -I "$HEADERS" "$HELPERS/reader.c" "$LIB" -L "$DYLIBS" -lssl.3 -lcrypto.3 -liconv -framework GSS -lcom_err \
    -Wl,-rpath,"$DYLIBS" -o "$WORK/reader" > "$WORK/cc.log" 2>&1; then
    cat "$WORK/cc.log" >&2
    cannot_run "reader.c failed to build"
fi

python3 -I "$HELPERS/fake_tds.py" > "$WORK/port" 2> "$WORK/server.log" &
SERVER_PID=$!
PORT=""
for _ in $(seq 1 50); do
    PORT="$(head -n 1 "$WORK/port")"
    [ -n "$PORT" ] && break
    sleep 0.1
done
if [ -z "$PORT" ]; then
    cat "$WORK/server.log" >&2
    cannot_run "fake_tds.py never reported a port"
fi

printf '[fake]\n\thost = 127.0.0.1\n\tport = %s\n\ttds version = 7.4\n\tconnect timeout = 10\n' "$PORT" \
    > "$WORK/freetds.conf"
"$WORK/reader" "$WORK/freetds.conf" fake > "$WORK/actual" 2> "$WORK/reader.log"
status=$?
if [ "$status" -eq 2 ]; then
    cat "$WORK/reader.log" "$WORK/server.log" >&2
    cannot_run "the reader could not log in to fake_tds.py"
fi

cat > "$WORK/expected" << 'EXPECTED'
cell varchar(20) empty: dbdatlen=0 dbdata=set
cell varchar(20) NULL: dbdatlen=0 dbdata=NULL
cell nvarchar(20) empty: dbdatlen=0 dbdata=set
cell nvarchar(20) NULL: dbdatlen=0 dbdata=NULL
cell nvarchar(max) empty: dbdatlen=0 dbdata=set
cell nvarchar(max) NULL: dbdatlen=0 dbdata=NULL
cell text empty: dbdatlen=0 dbdata=set
cell text NULL: dbdatlen=0 dbdata=NULL
cell varbinary(20) empty: dbdatlen=0 dbdata=set
cell varbinary(20) NULL: dbdatlen=0 dbdata=NULL
cell image empty: dbdatlen=0 dbdata=set
cell image NULL: dbdatlen=0 dbdata=NULL
cell varchar Japanese_CI_AS: '日本語ﾃｽﾄ①～'
cell varchar Chinese_PRC_CI_AS: '简体中文'
cell varchar Chinese_Taiwan_Stroke_CI_AS: '繁體中文'
cell varchar Korean_Wansung_CI_AS: '한국어'
cell varchar Thai_CI_AS: 'ภาษาไทย'
cell varchar Vietnamese_CI_AS: 'Đàn ơi'
cell varchar Polish_CI_AS: 'Zażółć'
cell varchar Cyrillic_General_CI_AS: 'Привет'
cell varchar Latin1_General_CI_AS: 'Café €'
cell varchar Greek_CI_AS: 'Ελληνικά'
cell varchar Turkish_CI_AS: 'ığş'
cell varchar Hebrew_CI_AS: 'שלום'
cell varchar Arabic_CI_AS: 'مرحبا'
cell varchar Lithuanian_CI_AS: 'Ąžuolas'
cell varchar SQL_Latin1_General_CP437_CI_AS: 'Ñandú ½¢'
cell varchar SQL_Latin1_General_CP850_CI_AS: 'Ñandú ½ø'
cell varchar Latin1_General_100_CI_AS_SC_UTF8: '日本語 😀'
cell char(8) Japanese_CI_AS: '清水    '
cell varchar Japanese_CI_AS 0xA0: 'A�B'
cell varchar Japanese_CI_AS 0x81 at the end: 'A�'
cell varchar(max) Japanese_CI_AS 0x81 at the end: 'A�'
cell varchar Japanese_CI_AS 0x81 alone: '�'
cell varchar(max) Japanese_CI_AS 0x81 alone: '�'
cell varchar(max) Japanese_CI_AS 0xA0 last of 1024: 1026 bytes, ends 'xxx�'
cell varchar(max) Japanese_CI_AS 0xA0 next to last of 1024: 1026 bytes, ends 'xx�y'
cell varchar(max) Japanese_CI_AS kanji across chunks: 9001 bytes, ends '日日'
cell varchar Chinese_PRC_CI_AS 0x80: '5€'
cell varchar Chinese_PRC_CI_AS 0xA2E3 0xA8BF: '��'
cell varchar Chinese_PRC_CI_AS among characters: '价格€�中'
cell varchar Chinese_PRC_CI_AS trail 0x80: '亐'
cell varchar Chinese_PRC_CI_AS 0xA2 0xE3 across characters: '阿恪皑俊'
cell varchar Chinese_PRC_CI_AS four bytes: '��'
cell varchar Chinese_PRC_CI_AS 0xFEA2 then A: '�A'
cell varchar Chinese_PRC_CI_AS 0x8130 then A: '�A'
cell varchar Japanese_CI_AS 0x8120 then A: '�A'
cell varchar Korean_Wansung_CI_AS 0x8120 then A: '�A'
cell varchar Chinese_Taiwan_Stroke_CI_AS 0x8140 then A: '�A'
cell varchar(max) Chinese_PRC_CI_AS 0xA2E3 across chunks: 1003 bytes, ends 'xxx�'
cell varchar(max) Chinese_Taiwan_Stroke_CI_AS 0x8140 across reads: 4099 bytes, ends 'xx�A'
cell varchar(max) Chinese_Taiwan_Stroke_CI_AS 0x8140 across chunks: 1004 bytes, ends 'xx�A'
cell varchar(max) Chinese_Taiwan_Stroke_CI_AS 0x81 at the end: 'A�'
cell varchar(max) Chinese_PRC_CI_AS 0x8130 across chunks: 1004 bytes, ends 'xx�A'
cell varchar Korean_Wansung_CI_AS 0xA2E8: '한�'
cell varchar Thai_CI_AS 0xDB 0xFC: 'ก��ข'
dto +05:30: type=43 dbconvert='Jan  2 2024  3:04:05:1234567AM'
dto +05:30: dbanydatecrack=SUCCEED 2024-01-02 03:04:05.123456700 tzone=330
dto -08:00: type=43 dbconvert='Jan  2 2024  8:04:05:PM'
dto -08:00: dbanydatecrack=SUCCEED 2024-01-02 20:04:05.000000000 tzone=-480
variant int: type=56 dbdatlen=4 dbdata=set dbconvert='42'
variant nvarchar: type=47 dbdatlen=7 dbdata=set 'Grüße'
variant int after nvarchar: type=56 dbdatlen=4 dbdata=set dbconvert='7'
variant varchar Chinese_PRC_CI_AS: type=47 dbdatlen=11 dbdata=set '价格 €5'
variant decimal(5,2): type=106 dbdatlen=5 dbdata=set dbconvert='12.34'
variant float: type=62 dbdatlen=8 dbdata=set dbconvert='0.5'
variant bit: type=50 dbdatlen=1 dbdata=set dbconvert='1'
variant money: type=60 dbdatlen=8 dbdata=set dbconvert='12.3456'
variant datetime: type=61 dbdatlen=8 dbdata=set dbconvert='Jan  2 2024  1:00:00:000AM'
variant date: type=40 dbdatlen=16 dbdata=set dbconvert='Jan  2 2024 12:00:00:AM'
variant datetime2(7): type=42 dbdatlen=16 dbdata=set dbconvert='Jan  2 2024  3:04:05:1234567AM'
variant datetimeoffset(0): type=43 dbdatlen=16 dbdata=set dbconvert='Jan  2 2024  8:04:05:PM'
variant uniqueidentifier: type=36 dbdatlen=16 dbdata=set dbconvert='03020100-0504-0706-0809-0A0B0C0D0E0F'
variant varbinary: type=45 dbdatlen=4 dbdata=set 0xDEADBEEF
variant NULL: type=-1 dbdatlen=0 dbdata=NULL
variant empty nvarchar: type=47 dbdatlen=0 dbdata=set ''
variant empty varbinary: type=45 dbdatlen=0 dbdata=set 0x
count set-prefix: dbcount 1
count nocount-on: dbcount -1
EXPECTED

cat "$WORK/actual"
diff -u "$WORK/expected" "$WORK/actual" > "$WORK/diff"
differs=$?
if [ "$status" -eq 0 ] && [ "$differs" -eq 0 ]; then
    echo "OK: all $(wc -l < "$WORK/expected" | tr -d ' ') answers match"
    exit 0
fi

echo "" >&2
[ "$status" -eq 0 ] || echo "FAIL: the reader exited $status" >&2
if [ "$differs" -ne 0 ]; then
    echo "FAIL: db-lib's answers differ (- expected, + read):" >&2
    tail -n +3 "$WORK/diff" >&2
fi
cat "$WORK/reader.log" >&2
exit 1
