// Kills the stack's server, as a crash does, and starts it again over the same database and keys. It takes the binary and
// the settings from the tablepro-cloud clone whose `make e2e-stack PRODUCT=tablepro` runs, TABLEPRO_CLOUD_REPO.

import { execFileSync, spawn } from 'node:child_process';
import { openSync, realpathSync } from 'node:fs';
import { request } from 'node:http';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const repo = process.env.TABLEPRO_CLOUD_REPO;
if (!repo) {
  throw new Error('TABLEPRO_CLOUD_REPO is not set');
}
const from = (file) => import(pathToFileURL(join(repo, 'web/e2e/src', file)).href);
const { instances } = await from('stack.ts');
const { binary, fakePolarSettings, serverEnv, serverLog } = await from('servers.ts');
const instance = instances.tablepro;
const [step] = process.argv.slice(2);

function listening() {
  try {
    const pids = execFileSync('lsof', ['-nP', '-t', `-iTCP:${instance.port}`, '-sTCP:LISTEN'], { encoding: 'utf8' });
    return pids.trim().split('\n').filter(Boolean).map(Number);
  } catch {
    // lsof exits 1 when nothing listens.
    return [];
  }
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
    const asked = request(
      { host: '127.0.0.1', port: instance.port, path: '/readyz', headers: { Host: instance.hosts.api }, timeout: 1000 },
      (answer) => {
        answer.resume();
        resolve(answer.statusCode === 200);
      },
    );
    asked.on('error', () => resolve(false));
    asked.on('timeout', () => asked.destroy());
    asked.end();
  });
}

async function stop() {
  const pids = listening();
  if (pids.length === 0) {
    throw new Error(`nothing listens on ${instance.port}`);
  }
  for (const pid of pids) {
    const command = execFileSync('ps', ['-o', 'comm=', '-p', String(pid)], { encoding: 'utf8' }).trim();
    if (realpathSync(command) !== realpathSync(binary)) {
      throw new Error(`${command} listens on ${instance.port}, which is not the stack's server`);
    }
    process.kill(pid, 'SIGKILL');
  }
  await until('the server did not stop', () => listening().length === 0);
}

async function start() {
  const log = openSync(serverLog(instance), 'a');
  const env = serverEnv(instance, fakePolarSettings(instance));
  spawn(binary, ['serve'], { env, detached: true, stdio: ['ignore', log, log] }).unref();
  await until('the server was not ready', ready);
}

const run = { stop, start }[step];
if (run === undefined) {
  throw new Error(`no step ${step}: stop or start`);
}
await run();
