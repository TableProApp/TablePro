//
//  sybdb.h - FreeTDS db-lib stub header
//  Swift-compatible bridge: real libsybdb.a provides the implementation.
//
#ifndef _SYBDB_H_
#define _SYBDB_H_

#include "sybfront.h"

// Opaque connection and login types.
// Placeholder bodies allow Swift to use UnsafeMutablePointer<DBPROCESS>.
// The real FreeTDS structs are internal; we never access fields from Swift.
struct dbprocess { char _placeholder; };
typedef struct dbprocess DBPROCESS;
struct loginrec { char _placeholder; };
typedef struct loginrec LOGINREC;

// Column type constants (TDS wire types)
#define SYBCHAR         47
#define SYBVARCHAR      39
#define SYBNCHAR        175
#define SYBNVARCHAR     103
#define SYBTEXT         35
#define SYBNTEXT        99
#define SYBINT1         48
#define SYBINT2         52
#define SYBINT4         56
#define SYBINT8         127
#define SYBINTN         38
#define SYBFLT8         62
#define SYBREAL         59
#define SYBFLTN         109
#define SYBDECIMAL      106
#define SYBNUMERIC      108
#define SYBMONEY        60
#define SYBMONEY4       122
#define SYBMONEYN       110
#define SYBBIT          50
#define SYBBINARY       45
#define SYBVARBINARY    37
#define SYBIMAGE        34
#define SYBDATETIME     61
#define SYBDATETIME4    58
#define SYBDATETIMN     111
#define SYBUNIQUE       36

// Login property constants for dbsetlname() — values from FreeTDS master/include/sybdb.h
#define DBSETHOST       1
#define DBSETUSER       2
#define DBSETPWD        3
#define DBSETAPP        5
#define DBSETBCP        6
#define DBSETNATLANG    7
#define DBSETCHARSET    10
#define DBSETPACKET     11
#define DBSETDBNAME     14
#define DBSETSERVERPRINCIPAL 103

// Convenience macros (match FreeTDS sybdb.h)
#define DBSETLHOST(x, y)    dbsetlname((x), (y), DBSETHOST)
#define DBSETLUSER(x, y)    dbsetlname((x), (y), DBSETUSER)
#define DBSETLPWD(x, y)     dbsetlname((x), (y), DBSETPWD)
#define DBSETLAPP(x, y)     dbsetlname((x), (y), DBSETAPP)

// TDS version constants — verified against FreeTDS 1.4 sybdb.h
#define DBVERSION_74    8   // TDS 7.4 (SQL Server 2012+)

// Error handler return codes
#define INT_CANCEL  2
#define INT_CONTINUE 1
#define INT_EXIT    4
// Valid only for SYBETIME: libtds sends an attention from the thread that timed out and keeps reading.
#define INT_TIMEOUT 3

// db-lib error numbers the driver acts on
#define SYBETIME    20003

// Error handler function types
typedef int (*EHANDLEFUNC)(DBPROCESS *dbproc, int severity, int dberr, int oserr,
                           const char *dberrstr, const char *oserrstr);
typedef int (*MHANDLEFUNC)(DBPROCESS *dbproc, DBINT msgno, int msgstate, int severity,
                           char *msgtext, char *srvname, char *proc, int line);

// Interrupt handler function types. db-lib calls the check once a second while it waits on the socket,
// and a handler answering INT_CANCEL reaches the error handler as SYBETIME.
typedef int (*DB_DBCHKINTR_FUNC)(void *dbproc);
typedef int (*DB_DBHNDLINTR_FUNC)(void *dbproc);

// Core db-lib API
extern RETCODE dbinit(void);
extern void dbexit(void);

extern LOGINREC *dblogin(void);
extern void dbloginfree(LOGINREC *loginrec);
extern RETCODE dbsetlname(LOGINREC *loginrec, const char *value, int which);
extern RETCODE dbsetlversion(LOGINREC *loginrec, BYTE version);

// The file libtds reads a server's freetds.conf entry from before any other: the encryption level, the CA file and
// the hostname check exist only there, because dbsetlname has no field for them.
extern void dbsetifile(char *filename);

// Microsoft Entra ID access token, sent in the LOGIN7 FEDAUTH feature extension instead of a
// user name and password. Added by scripts/patches/freetds/freetds-fedauth.patch; upstream
// FreeTDS has no federated authentication. Separate from dbsetlname() because that caps values
// at 128 bytes and writes them to the log, and an access token is neither short nor loggable.
extern RETCODE dbsetlfedauthtoken(LOGINREC *loginrec, const char *token);

// tdsdbopen is the real symbol; dbopen is a macro wrapper in the real header
// (msdblib=1 enables MS SQL Server behavior — required for SQL Server connections)
// Swift cannot expand C macros, so we expose a static inline function instead.
extern DBPROCESS *tdsdbopen(LOGINREC *loginrec, const char *servername, int msdblib);
static inline DBPROCESS *dbopen(LOGINREC *loginrec, const char *servername) {
    return tdsdbopen(loginrec, servername, 1);
}
extern RETCODE dbclose(DBPROCESS *dbproc);
extern RETCODE dbuse(DBPROCESS *dbproc, const char *name);
// The session's database, as the server last announced it. Read by dbuse() and by every request on the way.
extern char *dbname(DBPROCESS *dbproc);

extern RETCODE dbcmd(DBPROCESS *dbproc, const char *cmdstring);
extern RETCODE dbsqlexec(DBPROCESS *dbproc);
extern RETCODE dbresults(DBPROCESS *dbproc);
extern RETCODE dbnextrow(DBPROCESS *dbproc);
// Rows the current result set reported, which for a statement that returns no rows is the count
// the server put in DONE_IN_PROC. Valid only after dbresults() for that statement.
extern DBINT dbcount(DBPROCESS *dbproc);

extern int dbnumcols(DBPROCESS *dbproc);
extern char *dbcolname(DBPROCESS *dbproc, int colnum);
extern int dbcoltype(DBPROCESS *dbproc, int colnum);
// The type of the value a sql_variant column holds in the current row, -1 for a NULL. dbdata() gives that value as a
// column of this type holds it. Added by scripts/patches/freetds/freetds-variant-type.patch.
extern int dbvarianttype(DBPROCESS *dbproc, int colnum);
extern BYTE *dbdata(DBPROCESS *dbproc, int colnum);
extern DBINT dbdatlen(DBPROCESS *dbproc, int colnum);

extern RETCODE dbcancel(DBPROCESS *dbproc);
extern RETCODE dbcanquery(DBPROCESS *dbproc);
extern void dbsetinterrupt(DBPROCESS *dbproc, DB_DBCHKINTR_FUNC chkintr, DB_DBHNDLINTR_FUNC hndlintr);

// Type conversion — converts a column value to a different TDS type (e.g. to SYBCHAR for display)
extern DBINT dbconvert(DBPROCESS *dbproc, int srctype, const BYTE *src, DBINT srclen,
                       int desttype, BYTE *dest, DBINT destlen);

// dbconvert's text for a datetimeoffset leaves the offset out; dbanydatecrack reports it in tzone, in minutes.
// FreeTDS 1.4.22 declares a Microsoft and a Sybase spelling of this struct with the same twelve DBINTs.
#ifndef TABLEPRO_DBDATEREC2
#define TABLEPRO_DBDATEREC2
typedef struct dbdaterec2 {
    DBINT year;
    DBINT quarter;
    DBINT month;
    DBINT day;
    DBINT dayofyear;
    DBINT week;
    DBINT weekday;
    DBINT hour;
    DBINT minute;
    DBINT second;
    DBINT nanosecond;
    DBINT tzone;
} DBDATEREC2;
#endif
extern RETCODE dbanydatecrack(DBPROCESS *dbproc, DBDATEREC2 *di, int type, const void *data);

extern EHANDLEFUNC dberrhandle(EHANDLEFUNC handler);
extern MHANDLEFUNC dbmsghandle(MHANDLEFUNC handler);

extern char *dbversion(void);

// Global login timeout in seconds. Applies to all subsequent dblogin/dbopen calls.
extern RETCODE dbsetlogintime(int seconds);

#endif /* _SYBDB_H_ */
