'use strict';

// What the stack's database holds, for a test that says what it must not, and a backup of it. Same NODE_PATH as portal.cjs.

const { execFileSync, spawn } = require('node:child_process');
const fs = require('node:fs');
const path = require('node:path');
const { stackDatabaseURL, withClient } = require('./stack-database.cjs');

function env(name) {
  const value = process.env[name];
  if (!value) {
    throw new Error(`${name} is not set`);
  }
  return value;
}

const [step] = process.argv.slice(2);
const databaseURL = stackDatabaseURL();
const pgDump = process.env.TABLEPRO_CLOUD_PG_DUMP ?? 'pg_dump';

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

// Every row of every table and a pg_dump, a line per find: `table needle` or `pg_dump needle`. TABLEPRO_CLOUD_NEEDLES has one needle per line.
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
  return [...found, ...(await inDump(needles)).map((needle) => `pg_dump ${needle}`)].join('\n');
}

// The needles a plain pg_dump of the whole database holds, which is what a backup keeps: large objects, defaults and
// comments too. TABLEPRO_CLOUD_PG_DUMP names a pg_dump at least as new as the server.
function inDump(needles) {
  const asked = needles.map((needle) => [needle, spellings(needle)]);
  const longest = Math.max(...asked.flatMap(([, all]) => all.map((spelling) => spelling.length)));
  const dump = spawn(pgDump, ['--dbname', databaseURL.href], {
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const found = new Set();
  let size = 0;
  let tail = '';
  // Bytes as characters: a needle is ASCII, and a chunk may end inside a character.
  dump.stdout.setEncoding('latin1');
  dump.stdout.on('data', (chunk) => {
    const text = tail + chunk;
    size += chunk.length;
    for (const [needle, all] of asked) {
      if (all.some((spelling) => text.includes(spelling))) {
        found.add(needle);
      }
    }
    tail = text.slice(-longest);
  });
  return new Promise((resolve, reject) => {
    dump.on('error', reject);
    dump.on('close', (code) => {
      if (code !== 0 || size === 0) {
        reject(new Error(`pg_dump ended with ${code} after ${size} characters`));
      } else {
        resolve([...found]);
      }
    });
  });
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

// The same of the personal scope of the account TABLEPRO_CLOUD_EMAIL.
async function accountRecords(client) {
  const { rows } = await client.query(
    `select r.kind, r.record_id, r.revision::int as revision, r.fields
     from sync_records r join sync_scopes s on s.id = r.scope_id join accounts a on a.id = s.account_id
     where a.email = $1 and r.fields is not null
     order by r.revision`,
    [env('TABLEPRO_CLOUD_EMAIL')],
  );
  return JSON.stringify(rows);
}

// The server says the team TABLEPRO_CLOUD_TEAM_ID was never encrypted, over the rows it has.
async function libraryOff(client) {
  const { rowCount } = await client.query(
    "update teams set library_state = 'off', library_sealed_from = 0 where id = $1 and library_state <> 'off'",
    [env('TABLEPRO_CLOUD_TEAM_ID')],
  );
  if (rowCount !== 1) {
    throw new Error('the team is not encrypted');
  }
}

function backup() {
  execFileSync(pgDump, ['--format=custom', '--file', env('TABLEPRO_CLOUD_BACKUP'), '--dbname', databaseURL.href], {
    stdio: 'inherit',
  });
}

// Over a server that is down. A database of the same name and owner, as an operator's restore leaves it.
async function restore() {
  const name = decodeURIComponent(databaseURL.pathname.slice(1));
  const maintenance = new URL(databaseURL);
  maintenance.pathname = '/postgres';
  await withClient(maintenance, async (client) => {
    const { rows } = await client.query('select pg_get_userbyid(datdba) as owner from pg_database where datname = $1', [name]);
    await client.query(`drop database ${quoted(name)}`);
    await client.query(`create database ${quoted(name)} owner ${quoted(rows[0].owner)}`);
  });
  const pgRestore = path.join(path.dirname(pgDump), 'pg_restore');
  const command = path.isAbsolute(pgDump) ? pgRestore : 'pg_restore';
  execFileSync(command, ['--exit-on-error', '--dbname', databaseURL.href, env('TABLEPRO_CLOUD_BACKUP')], { stdio: 'inherit' });
}

async function main() {
  const reads = { scan, records, 'account-records': accountRecords };
  if (step in reads) {
    fs.writeFileSync(env('TABLEPRO_CLOUD_OUTPUT'), await withClient(databaseURL, reads[step]));
  } else if (step === 'library-off') {
    await withClient(databaseURL, libraryOff);
  } else if (step === 'backup') {
    backup();
  } else if (step === 'restore') {
    await restore();
  } else {
    throw new Error(`no step ${step}: scan, records, account-records, library-off, backup or restore`);
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
