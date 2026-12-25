// Runs the statements of argv[2..] on the file argv[1], printing the first column of every row.
#include <stdio.h>
#include "sqlite3.h"

static int print_row(void *unused, int columns, char **values, char **names) {
    (void)unused;
    (void)names;
    if (columns > 0) printf("%s\n", values[0] ? values[0] : "NULL");
    return 0;
}

int main(int argc, char **argv) {
    sqlite3 *db = NULL;
    int rc = sqlite3_open(argv[1], &db);
    for (int i = 2; rc == SQLITE_OK && i < argc; i++) rc = sqlite3_exec(db, argv[i], print_row, NULL, NULL);
    if (rc != SQLITE_OK) fprintf(stderr, "%s\n", sqlite3_errmsg(db));
    sqlite3_close(db);
    return rc;
}
