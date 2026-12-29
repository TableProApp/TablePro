'use strict';

// What the stack's database holds, for a test that says what it must not. Same NODE_PATH as portal.cjs.

const fs = require('node:fs');
const { Client } = require('pg');

function env(name) {
  const value = process.env[name];
  if (!value) {
    throw new Error(`${name} is not set`);
  }
  return value;
}

const [step] = process.argv.slice(2);

function quoted(name) {
  return `"${name.replaceAll('"', '""')}"`;
}

// The text as a column shows it: itself, a bytea's hex, and base64 at each of the three offsets it can start at.
function spellings(needle) {
  const bytes = Buffer.from(needle, 'utf8');
  const found = new Set([needle, bytes.toString('hex')]);
  for (let offset = 0; offset < 3; offset += 1) {
    const encoded = Buffer.concat([Buffer.alloc(offset), bytes]).toString('base64');
    const start = Math.ceil((offset * 8) / 6);
    const end = Math.floor(((offset + bytes.length) * 8) / 6);
    const inner = encoded.slice(start, end);
    found.add(inner);
    found.add(inner.replaceAll('+', '-').replaceAll('/', '_'));
  }
  return [...found];
}

// Every row of every table, a line per find: `table needle`. TABLEPRO_CLOUD_NEEDLES has one needle per line.
async function scan(client) {
  const needles = env('TABLEPRO_CLOUD_NEEDLES').split('\n');
  const tables = await client.query(
    `select n.nspname as schema, c.relname as name
     from pg_class c join pg_namespace n on n.oid = c.relnamespace
     where c.relkind in ('r', 'm') and n.nspname !~ '^pg_' and n.nspname <> 'information_schema'
     order by 1, 2`,
  );
  if (!tables.rows.some((table) => table.name === 'sync_records')) {
    throw new Error('the database holds no sync_records, so this is not the stack');
  }
  const found = [];
  for (const table of tables.rows) {
    const { rows } = await client.query(
      `select distinct asked.needle
       from ${quoted(table.schema)}.${quoted(table.name)} as whole
       join unnest($1::text[], $2::text[]) as asked (needle, spelling) on strpos(whole::text, asked.spelling) > 0`,
      [needles.flatMap((needle) => spellings(needle).map(() => needle)), needles.flatMap(spellings)],
    );
    found.push(...rows.map((row) => `${table.schema}.${table.name} ${row.needle}`));
  }
  return found.join('\n');
}

// The team's records as the server would serve them, as JSON.
async function records(client) {
  const { rows } = await client.query(
    `select r.kind, r.record_id, r.revision::int as revision, r.fields, s.rotation_due
     from sync_records r join sync_scopes s on s.id = r.scope_id
     where s.team_id = $1 and r.fields is not null
     order by r.revision`,
    [env('TABLEPRO_CLOUD_TEAM_ID')],
  );
  return JSON.stringify(rows);
}

async function main() {
  const run = { scan, records }[step];
  if (run === undefined) {
    throw new Error(`no step ${step}: scan or records`);
  }
  const client = new Client({ connectionString: env('TABLEPRO_CLOUD_DATABASE_URL') });
  await client.connect();
  try {
    fs.writeFileSync(env('TABLEPRO_CLOUD_OUTPUT'), await run(client));
  } finally {
    await client.end();
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
