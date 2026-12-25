# The SQLCipher release both apps build, its options and its amalgamation. Sourced, never executed: build-sqlite.sh is
# the Mac build and ios/build-sqlite-ios.sh the iPhone and iPad one, so a database opens the same way in both.
#
# shellcheck shell=bash
# shellcheck disable=SC2034  # read by the scripts that source this

[ -n "${TABLEPRO_SQLCIPHER_SOURCED:-}" ] && return 0
TABLEPRO_SQLCIPHER_SOURCED=1

SQLCIPHER_VERSION="4.22.0"
SQLCIPHER_SHA256="da37fa00352b7f95fbea49edbe564bceb6279ba780fe011caf6c3bf4d9807089"
# The SQLite that SQLCipher release is based on, checked against its header below.
SQLITE_VERSION="3.55.0"

SQLITE_OPTIONS=(
    -DSQLITE_THREADSAFE=2
    -DSQLITE_DQS=3
    -DSQLITE_DEFAULT_MEMSTATUS=0
    -DSQLITE_DEFAULT_WAL_SYNCHRONOUS=1
    -DSQLITE_DEFAULT_CKPTFULLFSYNC=1
    -DSQLITE_DEFAULT_JOURNAL_SIZE_LIMIT=32768
    -DSQLITE_MAX_VARIABLE_NUMBER=500000
    -DSQLITE_USE_URI=1
    -DSQLITE_ENABLE_LOCKING_STYLE=1
    -DSQLITE_ENABLE_API_ARMOR
    -DSQLITE_ENABLE_BYTECODE_VTAB
    -DSQLITE_ENABLE_CARRAY
    -DSQLITE_ENABLE_COLUMN_METADATA
    -DSQLITE_ENABLE_DBSTAT_VTAB
    -DSQLITE_ENABLE_FTS3
    -DSQLITE_ENABLE_FTS3_PARENTHESIS
    -DSQLITE_ENABLE_FTS4
    -DSQLITE_ENABLE_FTS5
    -DSQLITE_ENABLE_MATH_FUNCTIONS
    -DSQLITE_ENABLE_NORMALIZE
    -DSQLITE_ENABLE_PERCENTILE
    -DSQLITE_ENABLE_PREUPDATE_HOOK
    -DSQLITE_ENABLE_RTREE
    -DSQLITE_ENABLE_SESSION
    -DSQLITE_ENABLE_SNAPSHOT
    -DSQLITE_ENABLE_STMT_SCANSTATUS
    -DSQLITE_ENABLE_UNKNOWN_SQL_FUNCTION
    -DSQLITE_ENABLE_UPDATE_DELETE_LIMIT
    -DHAVE_USLEEP=1
    -DSQLITE_HAS_CODEC
    -DSQLITE_TEMP_STORE=2
    -DSQLITE_EXTRA_INIT=sqlcipher_extra_init
    -DSQLITE_EXTRA_SHUTDOWN=sqlcipher_extra_shutdown
    -DSQLCIPHER_CRYPTO_CC
)

# Leaves sqlite3.c, sqlite3.h and sqlite3ext.h in $BUILD_DIR.
generate_amalgamation() {
    local tarball="$BUILD_DIR/sqlcipher-$SQLCIPHER_VERSION.tar.gz"
    echo ""
    echo "📥 Downloading SQLCipher $SQLCIPHER_VERSION..."
    curl -fSL "https://github.com/sqlcipher/sqlcipher/archive/refs/tags/v$SQLCIPHER_VERSION.tar.gz" -o "$tarball"
    verify_sha256 "$tarball" "$SQLCIPHER_SHA256"

    echo "🔨 Generating the amalgamation with UPDATE/DELETE ... LIMIT..."
    tar xzf "$tarball" -C "$BUILD_DIR"
    local source_dir="$BUILD_DIR/sqlcipher-$SQLCIPHER_VERSION"
    (cd "$source_dir" && run_quiet ./configure --enable-update-limit && run_quiet make sqlite3.c)
    if ! grep -qE "^#define SQLITE_VERSION +\"$SQLITE_VERSION\"" "$source_dir/sqlite3.h"; then
        echo "error: SQLCipher $SQLCIPHER_VERSION is not based on SQLite $SQLITE_VERSION" >&2
        exit 1
    fi
    cp "$source_dir/sqlite3.c" "$source_dir/sqlite3.h" "$source_dir/sqlite3ext.h" "$BUILD_DIR/"
}
