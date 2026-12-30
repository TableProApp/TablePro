// Kills the stack's server, as a crash does, and starts it again over the same database and keys. It takes the binary and
// the settings from the tablepro-cloud clone whose `make e2e-stack PRODUCT=tablepro` runs, TABLEPRO_CLOUD_REPO.

import { execFileSync, spawn } from 'node:child_process';
import { openSync, realpathSync } from 'node:fs';
import { createRequire } from 'node:module';
import { request } from 'node:http';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const { stackDatabaseURL } = createRequire(import.meta.url)('./stack-database.cjs');
const repo = process.env.TABLEPRO_CLOUD_REPO;
if (!repo) {
  throw new Error('TABLEPRO_CLOUD_REPO is not set');
}
const from = (file) => import(pathToFileURL(join(repo, 'web/e2e/src', file)).href);
const { instances } = await from('stack.ts');
const { binary, fakePolarSettings, instanceDir, serverEnv, serverLog } = await from('servers.ts');
const instance = instances.tablepro;
const [step] = process.argv.slice(2);

const asked = new URL(process.env.TABLEPRO_CLOUD_API_URL ?? '').port;
if (asked !== String(instance.port)) {
  throw new Error(`the tests ask port ${asked} and the clone's stack is on ${instance.port}: set E2E_PORT as the stack had it`);
}
if (stackDatabaseURL().pathname !== `/${instance.databaseName}`) {
  throw new Error(`the tests name another database than the clone's stack, ${instance.databaseName}`);
}

// The stack's own, less what a run changes: which teams may encrypt their library, and a role of the server's own.
const env = serverEnv(instance, fakePolarSettings(instance));
if (process.env.TABLEPRO_CLOUD_SEALED_LIBRARY_TEAMS) {
  env.SEALED_LIBRARY_TEAMS = process.env.TABLEPRO_CLOUD_SEALED_LIBRARY_TEAMS;
}
if (process.env.TABLEPRO_CLOUD_SERVER_ROLE) {
  const url = new URL(env.DATABASE_URL);
  url.username = process.env.TABLEPRO_CLOUD_SERVER_ROLE;
  env.DATABASE_URL = url.href;
}

function listening() {
  try {
    const pids = execFileSync('lsof', ['-nP', '-t', `-iTCP:${instance.port}`, '-sTCP:LISTEN'], { encoding: 'utf8' });
    return pids.trim().split('\n').filter(Boolean).map(Number);
  } catch {
    // lsof exits 1 when nothing listens.
    return [];
  }
}

// This stack's server, started by the stack or here: its binary, over its keys.
function isTheStacks(pid) {
  const ps = (...args) => execFileSync('ps', [...args, '-p', String(pid)], { encoding: 'utf8' }).trim();
  const command = ps('-o', 'comm=');
  const keys = ` CREDENTIALS_DIRECTORY=${join(instanceDir(instance), 'keys')} `;
  return realpathSync(command) === realpathSync(binary) && `${ps('eww', '-o', 'command=')} `.includes(keys);
}

async function until(what, holds) {
  const deadline = Date.now() + 30_000;
  while (Date.now() < deadline) {
    if (await holds()) {
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
  throw new Error(`${what} within 30 seconds; see ${serverLog(instance)}`);
}

function ready() {
  return new Promise((resolve) => {
    const probe = request(
      { host: '127.0.0.1', port: instance.port, path: '/readyz', headers: { Host: instance.hosts.api }, timeout: 1000 },
      (answer) => {
        answer.resume();
        resolve(answer.statusCode === 200);
      },
    );
    probe.on('error', () => resolve(false));
    probe.on('timeout', () => probe.destroy());
    probe.end();
  });
}

async function stop() {
  const pids = listening();
  if (pids.length === 0) {
    throw new Error(`nothing listens on ${instance.port}`);
  }
  for (const pid of pids) {
    if (!isTheStacks(pid)) {
      throw new Error(`process ${pid} listens on ${instance.port} and is not this stack's server`);
    }
    process.kill(pid, 'SIGKILL');
  }
  await until('the server did not stop', () => listening().length === 0);
}

async function start() {
  if (listening().length > 0) {
    throw new Error(`something already listens on ${instance.port}`);
  }
  const log = openSync(serverLog(instance), 'a');
  spawn(binary, ['serve'], { env, detached: true, stdio: ['ignore', log, log] }).unref();
  await until('the server was not ready', ready);
}

// What an operator runs after a restore, before the server starts again.
function newEpoch() {
  execFileSync(binary, ['sync', 'new-epoch'], { env, stdio: 'inherit' });
}

const run = { stop, start, 'new-epoch': newEpoch }[step];
if (run === undefined) {
  throw new Error(`no step ${step}: stop, start or new-epoch`);
}
await run();
