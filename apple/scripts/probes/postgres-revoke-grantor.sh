#!/usr/bin/env bash
# Checks the column grants PostgreSQLPrincipalQueries.columnGrants says a table REVOKE takes along against what the
# server does. Each case builds roles and grants, reads the query as the revoking role, runs the REVOKE in a transaction
# that rolls back, and compares the column grants that went with the ones marked `taken`. A case marked `undecided`
# passes when the read says so. Needs a superuser connection: psql's defaults, or PG* variables.
# Usage: apple/scripts/probes/postgres-revoke-grantor.sh
set -euo pipefail

db=tablepro_probe_revoke_grantor
psql -X -q -d postgres -c "DROP DATABASE IF EXISTS $db" -c "CREATE DATABASE $db"
trap 'psql -X -q -d postgres -c "DROP DATABASE IF EXISTS '"$db"'" >/dev/null 2>&1 || true' EXIT
run() { psql -X -q -v ON_ERROR_STOP=1 -d "$db" "$@"; }

# The query as the driver sends it, for grantee tprg_g. Keep it in step with columnGrants.
read -r -d '' COLUMN_GRANTS <<'SQL' || true
SELECT s.relname || '.' || s.attname || ' ' || (s.acl).privilege_type || ' by ' || pg_catalog.pg_get_userbyid((s.acl).grantor),
       CASE
           WHEN me.rolsuper OR me.oid = s.relowner THEN
               CASE WHEN (s.acl).grantor = s.relowner THEN 'taken' ELSE 'kept' END
           WHEN me.oid = ANY (pick.roles) THEN
               CASE WHEN (s.acl).grantor = me.oid THEN 'taken' ELSE 'kept' END
           WHEN NOT COALESCE((s.acl).grantor = ANY (pick.roles), false) THEN 'kept'
           WHEN pg_catalog.array_length(pick.roles, 1) = 1 THEN 'taken'
           ELSE 'undecided'
       END
FROM (
    SELECT n.nspname, c.relname, c.relowner, c.relacl, a.attname, a.attacl, pg_catalog.aclexplode(a.attacl) AS acl
    FROM pg_catalog.pg_attribute a
    JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
    JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
    WHERE a.attacl IS NOT NULL
      AND a.attnum > 0
      AND NOT a.attisdropped
      AND n.nspname NOT IN ('pg_catalog', 'information_schema')
) s
CROSS JOIN (SELECT r.oid, r.rolsuper FROM pg_catalog.pg_roles r WHERE r.rolname = current_user) me
CROSS JOIN LATERAL (
    SELECT pg_catalog.array_agg(k.oid) AS roles
    FROM pg_catalog.pg_roles k
    WHERE pg_catalog.pg_has_role(me.oid, k.oid, 'USAGE')
      AND (k.oid = s.relowner OR EXISTS (
          SELECT 1
          FROM pg_catalog.aclexplode(pg_catalog.array_cat(s.relacl, s.attacl)) item
          WHERE item.grantee = k.oid AND item.privilege_type = (s.acl).privilege_type AND item.is_grantable
      ))
) pick
JOIN pg_catalog.pg_roles r ON r.oid = (s.acl).grantee
WHERE r.rolname = 'tprg_g'
ORDER BY 1
SQL

column_grants() {
    run -At -c "SELECT s.relname || '.' || s.attname || ' ' || (s.acl).privilege_type || ' by ' || pg_catalog.pg_get_userbyid((s.acl).grantor)
        FROM (SELECT c.relname, a.attname, pg_catalog.aclexplode(a.attacl) AS acl FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid
              WHERE c.relname = 't' AND a.attacl IS NOT NULL) s
        WHERE (s.acl).grantee = 'tprg_g'::regrole ORDER BY 1"
}

roles=(tprg_o tprg_u tprg_x tprg_y tprg_g)
# Roles belong to the cluster, so each case starts from new ones and the run leaves none behind.
drop_roles() {
    run -c "DROP TABLE IF EXISTS t" >/dev/null
    for role in "${roles[@]}"; do
        run -c "DO \$\$ BEGIN IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '$role') THEN EXECUTE 'DROP OWNED BY $role CASCADE'; EXECUTE 'DROP ROLE $role'; END IF; END \$\$" >/dev/null
    done
}
reset_roles() {
    drop_roles
    for role in "${roles[@]}"; do run -c "CREATE ROLE $role"; done
}

failures=0
# $1 name, $2 setup SQL (run as superuser), $3 the role the REVOKE runs as
check() {
    local name=$1 setup=$2 as=$3
    reset_roles
    run -c "CREATE TABLE t (a int, b int)" -c "ALTER TABLE t OWNER TO tprg_o" -c "$setup"
    local marked before after taken undecided gone
    marked=$(run -At -F '|' -c "SET ROLE $as" -c "$COLUMN_GRANTS")
    before=$(column_grants)
    after=$(run -At -c "BEGIN" -c "SET ROLE $as" -c "REVOKE SELECT ON t FROM tprg_g" -c "RESET ROLE" \
        -c "SELECT s.relname || '.' || s.attname || ' ' || (s.acl).privilege_type || ' by ' || pg_catalog.pg_get_userbyid((s.acl).grantor)
            FROM (SELECT c.relname, a.attname, pg_catalog.aclexplode(a.attacl) AS acl FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid
                  WHERE c.relname = 't' AND a.attacl IS NOT NULL) s
            WHERE (s.acl).grantee = 'tprg_g'::regrole ORDER BY 1" -c "ROLLBACK" 2>/dev/null) || after=$before  # a refused REVOKE takes nothing
    taken=$(printf '%s\n' "$marked" | awk -F'|' '$2 == "taken" && $1 ~ / SELECT / { print $1 }' | sort)
    undecided=$(printf '%s\n' "$marked" | awk -F'|' '$2 == "undecided" && $1 ~ / SELECT / { print $1 }' | sort)
    gone=$(comm -23 <(printf '%s\n' "$before" | sort) <(printf '%s\n' "$after" | sort) | sed '/^$/d')
    if [[ -n "$undecided" ]]; then
        echo "ok    $name: undecided ($undecided)"
    elif [[ "$taken" == "$gone" ]]; then
        echo "ok    $name: taken [${taken//$'\n'/, }]"
    else
        echo "FAIL  $name: marked taken [${taken//$'\n'/, }], server took [${gone//$'\n'/, }]"
        failures=$((failures + 1))
    fi
}


check "owner revokes" \
    "GRANT SELECT (a) ON t TO tprg_g; GRANT SELECT ON t TO tprg_u WITH GRANT OPTION; SET ROLE tprg_u; GRANT SELECT (b) ON t TO tprg_g; RESET ROLE" tprg_o
check "member of the owner, holding the option itself" \
    "GRANT tprg_o TO tprg_u; GRANT SELECT (a) ON t TO tprg_g; GRANT SELECT ON t TO tprg_u WITH GRANT OPTION; SET ROLE tprg_u; GRANT SELECT (b) ON t TO tprg_g; RESET ROLE" tprg_u
check "member of the owner only" \
    "GRANT tprg_o TO tprg_u; GRANT SELECT (a) ON t TO tprg_g; GRANT SELECT ON t TO tprg_x WITH GRANT OPTION; SET ROLE tprg_x; GRANT SELECT (b) ON t TO tprg_g; RESET ROLE" tprg_u
check "inherits the option from one role" \
    "GRANT tprg_x TO tprg_u; GRANT SELECT ON t TO tprg_x WITH GRANT OPTION; SET ROLE tprg_x; GRANT SELECT (a) ON t TO tprg_g; RESET ROLE; GRANT SELECT (b) ON t TO tprg_g" tprg_u
check "inherits a column option from one role" \
    "GRANT tprg_x TO tprg_u; GRANT SELECT (a) ON t TO tprg_x WITH GRANT OPTION; SET ROLE tprg_x; GRANT SELECT (a) ON t TO tprg_g; RESET ROLE; GRANT SELECT ON t TO tprg_u; GRANT SELECT (b) ON t TO tprg_g" tprg_u
check "membership without inherit" \
    "GRANT tprg_x TO tprg_u WITH INHERIT FALSE; GRANT SELECT ON t TO tprg_x WITH GRANT OPTION; SET ROLE tprg_x; GRANT SELECT (a) ON t TO tprg_g; RESET ROLE; GRANT SELECT ON t TO tprg_u" tprg_u
check "two roles hold the option, one made the grant" \
    "GRANT tprg_x TO tprg_u; GRANT tprg_y TO tprg_u; GRANT SELECT ON t TO tprg_x WITH GRANT OPTION; GRANT SELECT ON t TO tprg_y WITH GRANT OPTION; SET ROLE tprg_x; GRANT SELECT (a) ON t TO tprg_g; RESET ROLE" tprg_u
check "two roles hold the option, neither made the grant" \
    "GRANT tprg_x TO tprg_u; GRANT tprg_y TO tprg_u; GRANT SELECT ON t TO tprg_x WITH GRANT OPTION; GRANT SELECT ON t TO tprg_y WITH GRANT OPTION; GRANT SELECT (a) ON t TO tprg_g" tprg_u
check "superuser revokes" \
    "GRANT SELECT (a) ON t TO tprg_g; GRANT SELECT ON t TO tprg_u WITH GRANT OPTION; SET ROLE tprg_u; GRANT SELECT (b) ON t TO tprg_g; RESET ROLE" "$(psql -X -At -d postgres -c 'SELECT current_user')"

drop_roles
[[ $failures -eq 0 ]] && echo "PASS" || { echo "FAIL: $failures"; exit 1; }
