#!/usr/bin/env bash
# Checks what PostgreSQLPrincipalQueries' grant reads say a one-privilege REVOKE from the session does to each grant
# (`taken`, `kept`, `undecided`) against what the server does. Each case makes its roles and table, reads the table and
# column grants as the revoking role, runs the REVOKE in a transaction that rolls back, and compares the grants that
# went with the ones read as `taken`. The grants read as `undecided` must be the ones the case names, and are left out
# of the comparison. Needs a superuser connection: psql's defaults, or PG* variables. It makes one database and roles
# named after a random suffix, and drops only those.
# Usage: apple/scripts/probes/postgres-revoke-grantor.sh
set -euo pipefail

suffix=$(printf '%04x%04x' "$RANDOM" "$RANDOM")
db="tprg_$suffix"
o="tprg_${suffix}_o" u="tprg_${suffix}_u" x="tprg_${suffix}_x" y="tprg_${suffix}_y" g="tprg_${suffix}_g"
roles=("$o" "$u" "$x" "$y" "$g")
superuser=$(psql -X -At -d postgres -c 'SELECT current_user')
# One case sets a membership's INHERIT option, which PostgreSQL 16 added.
if (( $(psql -X -At -d postgres -c 'SHOW server_version_num') < 160000 )); then
    echo "The probe needs PostgreSQL 16 or later." >&2
    exit 1
fi

taken_names=$(psql -X -At -d postgres -c "SELECT count(*) FROM pg_roles WHERE rolname LIKE 'tprg\\_${suffix}\\_%'
    UNION ALL SELECT count(*) FROM pg_database WHERE datname = '$db'" | paste -sd+ - | bc)
if [[ "$taken_names" != 0 ]]; then
    echo "The names for suffix $suffix are in use. Run the probe again." >&2
    exit 1
fi
# Only what this run made goes.
made_db=0
cleanup() {
    if [[ $made_db == 1 ]]; then psql -X -q -d postgres -c "DROP DATABASE IF EXISTS $db" >/dev/null 2>&1 || true; fi
    for role in ${made_roles[@]+"${made_roles[@]}"}; do psql -X -q -d postgres -c "DROP ROLE IF EXISTS $role" >/dev/null 2>&1 || true; done
}
made_roles=()
trap cleanup EXIT
psql -X -q -d postgres -c "CREATE DATABASE $db"
made_db=1
run() { psql -X -q -v ON_ERROR_STOP=1 -d "$db" "$@"; }

# The grant reads as the driver sends them (withRevokeFate), labelled per grant. Keep them in step.
fate_query() { # $1 label columns, $2 objects, $3 owner column, $4 options
    cat <<SQL
SELECT $1 || ' by ' || pg_catalog.pg_get_userbyid((s.acl).grantor),
       CASE
           WHEN s.session_is_super OR s.session_role = s.$3 THEN
               CASE WHEN (s.acl).grantor = s.$3 THEN 'taken' ELSE 'kept' END
           WHEN s.session_role = ANY (s.pickers) THEN
               CASE WHEN (s.acl).grantor = s.session_role THEN 'taken' ELSE 'kept' END
           WHEN NOT COALESCE((s.acl).grantor = ANY (s.pickers), false) THEN 'kept'
           WHEN pg_catalog.array_length(s.pickers, 1) = 1 THEN 'taken'
           ELSE 'undecided'
       END,
       pg_catalog.pg_get_userbyid((s.acl).grantor)
FROM (
    SELECT o.*, me.oid AS session_role, me.rolsuper AS session_is_super,
           (SELECT pg_catalog.array_agg(c.role)
            FROM (
                SELECT o.$3 AS role
                UNION
                SELECT item.grantee
                FROM pg_catalog.aclexplode($4) item
                WHERE item.privilege_type = (o.acl).privilege_type AND item.is_grantable AND item.grantee <> 0
            ) c
            WHERE pg_catalog.pg_has_role(me.oid, c.role, 'USAGE')) AS pickers
    FROM ($2) o
    CROSS JOIN (SELECT r.oid, r.rolsuper FROM pg_catalog.pg_roles r WHERE r.rolname = current_user) me
) s
JOIN pg_roles r ON r.oid = (s.acl).grantee
WHERE r.rolname = '$g' AND (s.acl).privilege_type = 'SELECT'
SQL
}
TABLE_GRANTS=$(fate_query "s.relname || ' ' || (s.acl).privilege_type" \
    "SELECT c.relname, c.relowner, c.relacl, pg_catalog.aclexplode(c.relacl) AS acl FROM pg_class c WHERE c.relname = 't'" \
    relowner "o.relacl")
COLUMN_GRANTS=$(fate_query "s.relname || '.' || s.attname || ' ' || (s.acl).privilege_type" \
    "SELECT c.relname, c.relowner, c.relacl, a.attname, a.attacl, pg_catalog.aclexplode(a.attacl) AS acl
     FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid WHERE c.relname = 't' AND a.attacl IS NOT NULL AND a.attnum > 0" \
    relowner "pg_catalog.array_cat(o.relacl, o.attacl)")
HELD="SELECT label FROM (
    SELECT 't SELECT by ' || pg_catalog.pg_get_userbyid((e).grantor) AS label, (e).grantee, (e).privilege_type
    FROM (SELECT pg_catalog.aclexplode(c.relacl) AS e FROM pg_class c WHERE c.relname = 't') t
    UNION ALL
    SELECT 't.' || a.attname || ' SELECT by ' || pg_catalog.pg_get_userbyid((a.e).grantor), (a.e).grantee, (a.e).privilege_type
    FROM (SELECT attname, pg_catalog.aclexplode(attacl) AS e FROM pg_attribute WHERE attrelid = 't'::regclass AND attacl IS NOT NULL) a
) h WHERE grantee = '$g'::regrole AND privilege_type = 'SELECT' ORDER BY 1"

failures=0
# $1 name, $2 setup SQL run as the superuser, $3 the role the REVOKE runs as, $4 the REVOKE, $5 the grants read as
# undecided, one per line
check() {
    local name=$1 setup=$2 as=$3 revoke=$4 expected=${5:-}
    run -c "DROP TABLE IF EXISTS t" >/dev/null
    # The roles are this run's own, made again so no membership or grant of the last case stays.
    for role in ${made_roles[@]+"${made_roles[@]}"}; do run -c "DROP OWNED BY $role CASCADE" -c "DROP ROLE $role" >/dev/null; done
    made_roles=()
    for role in "${roles[@]}"; do run -c "CREATE ROLE $role"; made_roles+=("$role"); done
    run -c "CREATE TABLE t (a int, b int)" -c "ALTER TABLE t OWNER TO $o" -c "$setup"
    local marked before after taken undecided gone
    marked=$(run -At -F '|' -c "SET ROLE $as" -c "$TABLE_GRANTS" -c "$COLUMN_GRANTS")
    before=$(run -At -c "$HELD")
    after=$(run -At -c "BEGIN" -c "SET ROLE $as" -c "$revoke" -c "RESET ROLE" -c "$HELD" -c "ROLLBACK" 2>/dev/null) \
        || after=$before # a refused REVOKE takes nothing
    undecided=$(printf '%s\n' "$marked" | awk -F'|' '$2 == "undecided" { print $1 }' | sort)
    taken=$(printf '%s\n' "$marked" | awk -F'|' '$2 == "taken" { print $1 }' | sort)
    gone=$(comm -23 <(printf '%s\n' "$before" | sort) <(printf '%s\n' "$after" | sort) | sed '/^$/d')
    gone=$(comm -23 <(printf '%s\n' "$gone") <(printf '%s\n' "$undecided") | sed '/^$/d')
    # A revoke reaches only the grants it names: the table's and, for a table revoke, its columns'.
    if [[ "$revoke" == *"SELECT ("* ]]; then taken=$(printf '%s\n' "$taken" | grep '^t\.' || true); fi
    expected=$(printf '%s\n' "$expected" | sed '/^$/d' | sort)
    if [[ "$undecided" != "$expected" ]]; then
        echo "FAIL  $name: undecided [${undecided//$'\n'/, }], expected [${expected//$'\n'/, }]"
        failures=$((failures + 1))
    elif [[ "$taken" != "$gone" ]]; then
        echo "FAIL  $name: read as taken [${taken//$'\n'/, }], the server took [${gone//$'\n'/, }]"
        failures=$((failures + 1))
    else
        echo "ok    $name: taken [${taken//$'\n'/, }]${undecided:+, undecided [${undecided//$'\n'/, }]}"
    fi
}

table="REVOKE SELECT ON t FROM $g"
check "owner revokes" \
    "GRANT SELECT (a) ON t TO $g; GRANT SELECT ON t TO $u WITH GRANT OPTION; SET ROLE $u; GRANT SELECT (b) ON t TO $g" "$o" "$table"
check "superuser revokes" \
    "GRANT SELECT ON t TO $g; GRANT SELECT ON t TO $u WITH GRANT OPTION; SET ROLE $u; GRANT SELECT (b) ON t TO $g" "$superuser" "$table"
check "member of the owner, holding the option itself" \
    "GRANT $o TO $u; GRANT SELECT ON t TO $g; GRANT SELECT (a) ON t TO $g; GRANT SELECT ON t TO $u WITH GRANT OPTION;
     SET ROLE $u; GRANT SELECT (b) ON t TO $g" "$u" "$table"
check "member of the owner only" \
    "GRANT $o TO $u; GRANT SELECT (a) ON t TO $g; GRANT SELECT ON t TO $x WITH GRANT OPTION; SET ROLE $x; GRANT SELECT (b) ON t TO $g" \
    "$u" "$table"
check "inherits the option from one role" \
    "GRANT $x TO $u; GRANT SELECT ON t TO $x WITH GRANT OPTION; SET ROLE $x; GRANT SELECT ON t TO $g; GRANT SELECT (a) ON t TO $g;
     RESET ROLE; GRANT SELECT (b) ON t TO $g" "$u" "$table"
check "inherits a column option from one role" \
    "GRANT $x TO $u; GRANT SELECT (a) ON t TO $x WITH GRANT OPTION; SET ROLE $x; GRANT SELECT (a) ON t TO $g; RESET ROLE;
     GRANT SELECT ON t TO $u; GRANT SELECT (b) ON t TO $g" "$u" "$table"
check "membership without inherit" \
    "GRANT $x TO $u WITH INHERIT FALSE; GRANT SELECT ON t TO $x WITH GRANT OPTION; SET ROLE $x; GRANT SELECT (a) ON t TO $g;
     RESET ROLE; GRANT SELECT ON t TO $u" "$u" "$table"
check "the table grant was made by another role" \
    "GRANT SELECT ON t TO $g; GRANT SELECT ON t TO $u WITH GRANT OPTION" "$u" "$table"
check "two roles hold the option, one made the grants" \
    "GRANT $x TO $u; GRANT $y TO $u; GRANT SELECT ON t TO $x WITH GRANT OPTION; GRANT SELECT ON t TO $y WITH GRANT OPTION;
     SET ROLE $x; GRANT SELECT ON t TO $g; GRANT SELECT (a) ON t TO $g" "$u" "$table" "t SELECT by $x
t.a SELECT by $x"
check "two roles hold the option, neither made the grant" \
    "GRANT $x TO $u; GRANT $y TO $u; GRANT SELECT ON t TO $x WITH GRANT OPTION; GRANT SELECT ON t TO $y WITH GRANT OPTION;
     GRANT SELECT (a) ON t TO $g" "$u" "$table"
check "a column revoke" \
    "GRANT $x TO $u; GRANT SELECT ON t TO $x WITH GRANT OPTION; SET ROLE $x; GRANT SELECT (a) ON t TO $g; RESET ROLE;
     GRANT SELECT (b) ON t TO $g" "$u" "REVOKE SELECT (a, b) ON t FROM $g"

[[ $failures -eq 0 ]] && echo "PASS" || { echo "FAIL: $failures"; exit 1; }
