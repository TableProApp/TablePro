'use strict';

// The stack's database, and no other: a localhost address can be a tunnel, so the name `make e2e-stack` gives is asked
// for too.

const { Client } = require('pg');

function stackDatabaseURL() {
  const value = process.env.TABLEPRO_CLOUD_DATABASE_URL;
  if (!value) {
    throw new Error('TABLEPRO_CLOUD_DATABASE_URL is not set');
  }
  const url = new URL(value);
  const local = ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname) || url.hostname.endsWith('.localhost');
  // pg and pg_dump both take a host or a database named here over the ones above.
  const redirected = ['host', 'hostaddr', 'port', 'dbname', 'service'].some((name) => url.searchParams.has(name));
  if (!local || redirected || !url.pathname.startsWith('/tablepro_cloud_e2e_')) {
    throw new Error(`${url.hostname}${url.pathname} is not a private stack's database`);
  }
  return url;
}

async function withClient(url, run) {
  const client = new Client({ connectionString: url.href });
  await client.connect();
  try {
    return await run(client);
  } finally {
    await client.end();
  }
}

module.exports = { stackDatabaseURL, withClient };
