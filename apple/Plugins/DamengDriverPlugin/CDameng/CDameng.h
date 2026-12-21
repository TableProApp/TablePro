#ifndef CDameng_h
#define CDameng_h

#include <Security/Security.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct TpDmConnection TpDmConnection;
typedef struct TpDmError TpDmError;
typedef struct TpDmResult TpDmResult;

/*
 * Ownership and lifetime rules:
 * - Input byte pointers must remain valid for their accompanying length until
 *   the function returns.
 * - Connection handles are exclusively owned by the caller, must not be used
 *   concurrently, and must be released exactly once with tp_dm_disconnect.
 *   tp_dm_cancel and tp_dm_cancel_reset are the exception: they only set or
 *   clear a flag, are safe from any thread while a call is in flight, and
 *   never block.
 * - Result and error handles must be released exactly once with their matching
 *   free function. Byte pointers borrowed from them remain valid only until the
 *   owning handle is released and must never be freed directly.
 * - Non-NULL output pointers must point to writable storage. On failure,
 *   error_out receives an owned error handle when diagnostic text is available.
 * - Passing a dangling handle or an invalid pointer is undefined behavior.
 */

typedef struct TpDmConnectOptions {
    const uint8_t *host;
    size_t host_length;
    uint16_t port;
    const uint8_t *username;
    size_t username_length;
    const uint8_t *password;
    size_t password_length;
    /* Bounds the TCP connect and the login exchange. Zero is not allowed. */
    uint64_t connect_timeout_millis;
    /* The language the server writes its messages in, sent at login. */
    int32_t message_language;
    /*
     * The session time zone sent at login, in minutes east of UTC. The server
     * reads SQL literals in it, and TIMESTAMP WITH LOCAL TIME ZONE values are
     * shown in it.
     */
    int32_t session_time_zone_minutes;
    /*
     * The server decides whether TLS is used, in its STARTUP reply; the mode
     * decides which of those answers the client accepts.
     */
    int32_t tls_mode;
    /*
     * The name the server's certificate must carry, sent as SNI; empty checks it
     * against host. A tunnel's loopback forward names the server behind it.
     */
    const uint8_t *tls_server_name;
    size_t tls_server_name_length;
    /* Trust only these certificates; NULL trusts the system's roots. Retained. */
    CFArrayRef tls_anchor_certificates;
    /* Sent when the server asks for a client certificate; may be NULL. Retained. */
    SecIdentityRef tls_client_identity;
    CFArrayRef tls_client_certificate_chain;
} TpDmConnectOptions;

enum {
    TP_DM_LANGUAGE_CHINESE = 0,
    TP_DM_LANGUAGE_ENGLISH = 1,
};

enum {
    /* Refuses a server that requires TLS. */
    TP_DM_TLS_DISABLED = 0,
    /* Follows the server, without checking its certificate. */
    TP_DM_TLS_PREFERRED = 1,
    /* Refuses a server that does not encrypt the session. No certificate check. */
    TP_DM_TLS_REQUIRED = 2,
    /* As REQUIRED, and the certificate must chain to a trusted root. */
    TP_DM_TLS_VERIFY_CA = 3,
    /* As VERIFY_CA, and the certificate must name the host. */
    TP_DM_TLS_VERIFY_IDENTITY = 4,
};

TpDmConnection *tp_dm_connect(const TpDmConnectOptions *options, TpDmError **error_out);

void tp_dm_disconnect(TpDmConnection *connection);

/*
 * A statement with parameters is prepared first, and text goes in the binary form
 * of the type the server describes for its parameter, as DM's own drivers bind it:
 * the server converts text to a DOUBLE inexactly and parses a date by the session's
 * NLS format. Text that does not parse as that type goes as text.
 */
enum {
    TP_DM_PARAM_NULL = 0,
    /* UTF-8 text, sent in the database's character set. */
    TP_DM_PARAM_TEXT = 1,
    TP_DM_PARAM_BYTES = 2,
};

typedef struct TpDmParam {
    int32_t kind;
    const uint8_t *bytes;
    size_t length;
} TpDmParam;

/*
 * Runs one statement with its parameters bound on the wire, in placeholder order.
 * Whether rows come back is the server's answer, not the caller's guess.
 *
 * row_cap stops reading once that many rows are held; the result then reports
 * itself truncated. byte_limit stops reading at the row that takes the decoded
 * cells past that many bytes; zero means none. That row is kept, the result
 * reports itself truncated, and no LOB of the next row is requested. Text counts
 * its UTF-8 length, bytes their length, NULL nothing. timeout_seconds is sent to
 * the server; zero means none. A statement the server will not stop is abandoned
 * after the timeout plus a grace period, and that closes the connection.
 */
TpDmResult *tp_dm_execute(
    TpDmConnection *connection,
    const uint8_t *sql,
    size_t sql_length,
    const TpDmParam *params,
    size_t param_count,
    size_t row_cap,
    size_t byte_limit,
    uint32_t timeout_seconds,
    TpDmError **error_out
);

/*
 * Runs one statement and hands its rows over in batches of at most batch_rows,
 * each ended early by the row that takes it to batch_bytes in memory. No LOB of
 * the next row is requested before the callback returns. Each batch result is
 * borrowed for the duration of the callback only. The callback returns false to
 * stop: the server's cursor is closed and the call returns the final result. The
 * first batch carries the columns, even when it holds no rows. The returned
 * result holds no rows, only the affected count and server output.
 */
typedef bool (*TpDmBatchCallback)(void *context, const TpDmResult *batch);

TpDmResult *tp_dm_stream(
    TpDmConnection *connection,
    const uint8_t *sql,
    size_t sql_length,
    const TpDmParam *params,
    size_t param_count,
    size_t batch_rows,
    size_t batch_bytes,
    uint32_t timeout_seconds,
    void *context,
    TpDmBatchCallback on_batch,
    TpDmError **error_out
);

/*
 * Asks the statement in flight to stop. The executing call asks the server to
 * cancel it from a second session, keeps reading the reply, and leaves the
 * connection usable; only when the server does not answer in time is the
 * connection closed, which the error then reports. The flag stays set until
 * tp_dm_cancel_reset, so a call that finds it set before it sends anything
 * returns a cancellation and sends nothing.
 */
void tp_dm_cancel(const TpDmConnection *connection);

/* Clears a cancel left from earlier work; called as the next call is started. */
void tp_dm_cancel_reset(const TpDmConnection *connection);

bool tp_dm_begin(TpDmConnection *connection, TpDmError **error_out);
bool tp_dm_commit(TpDmConnection *connection, TpDmError **error_out);
bool tp_dm_rollback(TpDmConnection *connection, TpDmError **error_out);
bool tp_dm_ping(TpDmConnection *connection, TpDmError **error_out);

void tp_dm_result_free(TpDmResult *result);
size_t tp_dm_result_column_count(const TpDmResult *result);
size_t tp_dm_result_row_count(const TpDmResult *result);
uint64_t tp_dm_result_rows_affected(const TpDmResult *result);
double tp_dm_result_execution_time(const TpDmResult *result);
bool tp_dm_result_is_truncated(const TpDmResult *result);
const uint8_t *tp_dm_result_column_name(
    const TpDmResult *result,
    size_t column_index,
    size_t *length_out
);
const uint8_t *tp_dm_result_column_type(
    const TpDmResult *result,
    size_t column_index,
    size_t *length_out
);

enum {
    TP_DM_CELL_NULL = 0,
    TP_DM_CELL_TEXT = 1,
    TP_DM_CELL_BYTES = 2,
};

int32_t tp_dm_result_cell_kind(
    const TpDmResult *result,
    size_t row_index,
    size_t column_index
);
const uint8_t *tp_dm_result_cell_bytes(
    const TpDmResult *result,
    size_t row_index,
    size_t column_index,
    size_t *length_out
);

/*
 * The positive code a statement that succeeded with a warning returned, or zero.
 * 125 is a procedure, function or trigger created with compilation errors.
 */
int32_t tp_dm_result_warning_code(const TpDmResult *result);

/* PRINT and DBMS_OUTPUT text the statement produced, one line per entry. */
size_t tp_dm_result_output_line_count(const TpDmResult *result);
const uint8_t *tp_dm_result_output_line(
    const TpDmResult *result,
    size_t line_index,
    size_t *length_out
);

void tp_dm_error_free(TpDmError *error);
const uint8_t *tp_dm_error_message(const TpDmError *error, size_t *length_out);
/* The server's error code, or zero when the failure did not come from the server. */
int32_t tp_dm_error_code(const TpDmError *error);
/* True when the caller stopped the statement. Independent of connection loss. */
bool tp_dm_error_is_cancellation(const TpDmError *error);
/* True when the server's own timeout or the grace deadline ended the statement. */
bool tp_dm_error_is_timeout(const TpDmError *error);
/*
 * True when the failure closed the connection, so the handle can never serve another
 * statement. A statement the server rejected, cancelled or timed out reports false and
 * leaves the connection usable.
 */
bool tp_dm_error_is_connection_lost(const TpDmError *error);

enum {
    TP_DM_TLS_REFUSAL_NONE = 0,
    /* The mode needs TLS and the server offers none. */
    TP_DM_TLS_REFUSAL_SERVER_HAS_NO_TLS = 1,
    /* The server requires TLS and the mode is TP_DM_TLS_DISABLED. */
    TP_DM_TLS_REFUSAL_SERVER_REQUIRES_TLS = 2,
    /* The server uses TLS only to authenticate (ENABLE_ENCRYPT=2) and the mode needs an encrypted session. */
    TP_DM_TLS_REFUSAL_AUTHENTICATION_ONLY = 3,
    /* The server asks for an encryption the bridge does not speak: GMSSL, or a COMM_ENCRYPT_NAME cipher. */
    TP_DM_TLS_REFUSAL_UNSUPPORTED_ENCRYPTION = 4,
    /* The server certificate failed the mode's check; the message says why. */
    TP_DM_TLS_REFUSAL_CERTIFICATE = 5,
};

int32_t tp_dm_error_tls_refusal(const TpDmError *error);

#endif /* CDameng_h */
