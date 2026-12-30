'use strict';

// The browser steps of the tests that take tests/way_in. CommonJS: NODE_PATH reaches require() only.

const fs = require('node:fs');
const puppeteer = require('puppeteer');
const { stackDatabaseURL, withClient } = require('./stack-database.cjs');

function env(name) {
  const value = process.env[name];
  if (!value) {
    throw new Error(`${name} is not set`);
  }
  return value;
}

const accountURL = env('TABLEPRO_CLOUD_ACCOUNT_URL');
const mailURL = env('TABLEPRO_CLOUD_MAIL_URL');
const databaseURL = stackDatabaseURL();
const chrome = env('TABLEPRO_CLOUD_CHROME');
const email = env('TABLEPRO_CLOUD_EMAIL');
const machineName = env('TABLEPRO_CLOUD_MACHINE_NAME');
const profile = env('TABLEPRO_CLOUD_PROFILE');
const appName = process.env.TABLEPRO_CLOUD_APP_NAME ?? 'TablePro for Linux';
const grant = process.env.TABLEPRO_CLOUD_GRANT ?? '';
// Licensed devices to give the account before the app asks, the first with an offline file.
const seedDevices = Number(process.env.TABLEPRO_CLOUD_SEED_DEVICES ?? '0');
// Where the redirect to the app goes instead of to the app, for an app the browser cannot reach.
const callbackFile = process.env.TABLEPRO_CLOUD_CALLBACK_FILE ?? '';
const [step, authorizeURL] = process.argv.slice(2);
const signInSubject = /^Your TablePro sign-in code$/;

async function signInEmails() {
  const response = await fetch(`${mailURL}/_e2e/emails?to=${encodeURIComponent(email)}`);
  if (!response.ok) {
    throw new Error(`the fake SES answered ${response.status}`);
  }
  return (await response.json()).filter((sent) => signInSubject.test(sent.subject));
}

async function codeAfter(seen) {
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    const sent = (await signInEmails())[seen];
    const code = sent && /^\s*(\d{6})\s*$/m.exec(sent.text)?.[1];
    if (code) {
      return code;
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw new Error(`no sign-in code reached ${email}`);
}

// The stack sends 5 sign-in emails an hour per address and 20 per client IP.
async function hasSession(page) {
  await page.goto(`${accountURL}/`);
  await page.waitForFunction(
    () =>
      location.pathname.startsWith('/sign-in') ||
      [...document.querySelectorAll('button')].some(
        (button) => (button.getAttribute('aria-label') ?? '').startsWith('Account menu, '),
      ),
  );
  return !new URL(page.url()).pathname.startsWith('/sign-in');
}

async function signInToPortal(page) {
  if (await hasSession(page)) {
    return;
  }
  await page.goto(`${accountURL}/sign-in`);
  await enterCode(page);
  await page.locator('button[aria-label^="Account menu, "]').wait();
}

async function enterCode(page) {
  const seen = (await signInEmails()).length;
  await page.locator('::-p-aria(Email)').fill(email);
  await page.locator('::-p-aria([name="Continue with email"][role="button"])').click();
  await page.locator('::-p-aria([name="Check your email"][role="heading"])').wait();
  await page.locator('::-p-aria(6-digit code)').fill(await codeAfter(seen));
  await page.locator('::-p-aria([name="Sign in"][role="button"])').click();
  await page.waitForFunction(() => location.pathname === '/sign-in/passkey' || !location.pathname.startsWith('/sign-in'));
  if (new URL(page.url()).pathname === '/sign-in/passkey') {
    await page.locator('::-p-aria([name="Skip"][role="button"])').click();
    await page.waitForFunction(() => !location.pathname.startsWith('/sign-in'));
  }
}

// The rows an admin grant writes, as tablepro-cloud's web/e2e/src/seed.ts does.
async function grantStarter() {
  await withClient(databaseURL, async (client) => {
    const product = await client.query(
      "select id from products where plan = 'starter' and not archived order by cycle = 'lifetime' desc, polar_created_at desc limit 1",
    );
    const account = await client.query('select id from accounts where email = $1', [email]);
    if (product.rows.length === 0 || account.rows.length === 0) {
      throw new Error(`no Starter product or no account for ${email}`);
    }
    await client.query(
      "insert into licenses (account_id, product_id, source, starts_at, note) values ($1, $2, 'manual', now(), 'tablepro-account stack test')",
      [account.rows[0].id, product.rows[0].id],
    );
  });
}

// Seeded as a machine on another account's license would be: the rows POST /v2/devices and an offline file write.
async function seedLicensedDevices() {
  await withClient(databaseURL, async (client) => {
    const account = await client.query('select id from accounts where email = $1', [email]);
    for (let index = 0; index < seedDevices; index += 1) {
      const machineID = [...crypto.getRandomValues(new Uint8Array(32))].map((byte) => byte.toString(16).padStart(2, '0')).join('');
      await client.query(
        `insert into devices (product, account_id, machine_id, platform, name, app_version, os_version, licensed_at, last_seen_at, offline_until)
         values ('tablepro', $1, $2, 'linux', $3, '0.1.0', 'Ubuntu 26.04', now() - interval '1 day', now() - interval '2 hours', $4)`,
        [account.rows[0].id, machineID, `Seeded ${index + 1}`, index === 0 ? new Date(Date.now() + 30 * 86_400_000) : null],
      );
    }
  });
}

async function approve(page) {
  const callback = new URL('/oauth/callback', new URL(authorizeURL).searchParams.get('redirect_uri'));
  if (callbackFile !== '') {
    await page.setRequestInterception(true);
    page.on('request', (request) => {
      if (request.url().startsWith(callback.href)) {
        fs.writeFileSync(callbackFile, request.url());
        request.respond({ status: 200, contentType: 'text/plain', body: 'Back in the app' });
      } else {
        request.continue();
      }
    });
  }
  await page.goto(authorizeURL);
  let shown = await shows(page, callback.origin, ['consent', 'sign-in']);
  while (shown !== 'app') {
    if (shown === 'consent') {
      const heading = await page.locator('h1').map((element) => element.textContent).wait();
      if (!heading.includes(machineName)) {
        throw new Error(`the confirmation screen does not name the machine: ${heading}`);
      }
      await page.locator(`::-p-aria([name="Sign in to ${appName}"][role="button"])`).click();
      shown = await shows(page, callback.origin, ['app', 'stale', 'sign-in']);
    } else if (shown === 'stale') {
      await page.locator('::-p-aria([name="Sign in again"][role="button"])').click();
      shown = await shows(page, callback.origin, ['sign-in']);
    } else {
      await enterCode(page);
      shown = await shows(page, callback.origin, ['app', 'consent']);
    }
  }
}

// A step-up's request is refused on the consent page until the person signs in again, then asked once more.
async function shows(page, appOrigin, expected) {
  const found = await page.waitForFunction(
    (origin, consent, wanted) => {
      const button = (name) =>
        [...document.querySelectorAll('button')].some(
          (element) => !element.disabled && (element.getAttribute('aria-label') ?? element.textContent).trim() === name,
        );
      const now = [
        ['app', () => location.origin === origin && document.readyState === 'complete'],
        ['sign-in', () => location.pathname === '/sign-in' && document.querySelector('input') !== null],
        ['stale', () => button('Sign in again')],
        ['consent', () => button(consent)],
      ].find(([name, holds]) => wanted.includes(name) && holds());
      return now?.[0];
    },
    {},
    appOrigin,
    `Sign in to ${appName}`,
    expected,
  );
  return found.jsonValue();
}

async function offlineFile(page) {
  const [status, body] = await page.evaluate(
    async (machineID, name) => {
      const response = await fetch('/api/offline-entitlements', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ machine_id: machineID, platform: 'linux', name }),
      });
      return [response.status, await response.text()];
    },
    env('TABLEPRO_CLOUD_MACHINE_ID'),
    machineName,
  );
  if (status !== 200) {
    throw new Error(`the portal answered ${status}: ${body}`);
  }
  fs.writeFileSync(env('TABLEPRO_CLOUD_OUTPUT'), body);
}

async function removeDevice(page) {
  await page.goto(`${accountURL}/devices`);
  await page.locator(`::-p-aria([name="Remove ${machineName}"][role="button"])`).click();
  await page.locator('::-p-aria([name="Remove device"][role="button"])').click();
  await page.waitForFunction((name) => document.body.innerText.includes(`Removed ${name}.`), {}, machineName);
}

// What the team's page sends, for the member TABLEPRO_CLOUD_MEMBER_EMAIL of the team whose TypeID is TABLEPRO_CLOUD_TEAM.
async function changeMember(page, request) {
  const team = env('TABLEPRO_CLOUD_TEAM');
  const member = env('TABLEPRO_CLOUD_MEMBER_EMAIL');
  const change = () =>
    page.evaluate(
      async (path, address, asked) => {
        const listed = await fetch(`${path}/members`);
        if (!listed.ok) {
          return [listed.status, await listed.text()];
        }
        const found = (await listed.json()).data.find((one) => one.email === address);
        if (found === undefined) {
          return [404, `no member ${address}`];
        }
        const response = await fetch(`${path}${asked.path.replace('{member}', found.id)}`, {
          method: asked.method,
          headers: { 'Content-Type': 'application/json' },
          body: asked.body && JSON.stringify(asked.body).replace('{member}', found.id),
        });
        return [response.status, await response.text()];
      },
      `/api/teams/${team}`,
      member,
      request,
    );
  let [status, body] = await change();
  if (status === 403 && body.includes('reauthentication_required')) {
    await page.goto(`${accountURL}/sign-in?reauthenticate=true`);
    await enterCode(page);
    [status, body] = await change();
  }
  if (status !== 200 && status !== 204) {
    throw new Error(`the portal answered ${status}: ${body}`);
  }
}

// The portal's own calls, as a page of an old tab makes them. Writes `METHOD path status body` per line.
async function call(page) {
  const lines = [];
  for (const asked of env('TABLEPRO_CLOUD_CALLS').split('\n')) {
    const [method, path] = asked.split(' ');
    const [status, body] = await page.evaluate(
      async (verb, target) => {
        const response = await fetch(target, { method: verb });
        return [response.status, await response.text()];
      },
      method,
      path,
    );
    lines.push(`${asked} ${status} ${body.trim()}`);
  }
  fs.writeFileSync(env('TABLEPRO_CLOUD_OUTPUT'), lines.join('\n'));
}

async function main() {
  const browser = await puppeteer.launch({
    executablePath: chrome,
    headless: 'shell',
    defaultViewport: { width: 1280, height: 800 },
    userDataDir: profile,
  });
  try {
    const page = await browser.newPage();
    await signInToPortal(page);
    if (step === 'approve') {
      if (grant === 'starter') {
        await grantStarter();
      }
      if (seedDevices > 0) {
        await seedLicensedDevices();
      }
      await approve(page);
    } else if (step === 'remove-device') {
      await removeDevice(page);
    } else if (step === 'offline-file') {
      await offlineFile(page);
    } else if (step === 'remove-member') {
      await changeMember(page, { method: 'DELETE', path: '/members/{member}' });
    } else if (step === 'member-role') {
      await changeMember(page, { method: 'PATCH', path: '/members/{member}', body: { role: env('TABLEPRO_CLOUD_MEMBER_ROLE') } });
    } else if (step === 'transfer-team') {
      await changeMember(page, { method: 'POST', path: '/transfer', body: { member_id: '{member}' } });
    } else if (step === 'call') {
      await call(page);
    } else {
      throw new Error(`no step ${step}: approve <authorize URL>, remove-device, offline-file, remove-member, member-role, transfer-team or call`);
    }
  } finally {
    await browser.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
