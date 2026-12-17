// The Certificates page on a scratch stack: a certificate added to cacert.pem by hand moves to
// etc\ssl\custom, can be removed and added back, and duplicates are skipped. The bundle is built
// from the template's copy of curl.se's (read only), so nothing is downloaded.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { TEMPLATE, WORK } from '../lib/pilotlight.mjs';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('certificates', { empty: true });

const ssl = path.join(WORK, 'certificates', 'no-stack', 'etc', 'ssl');
const BEGIN = '-----BEGIN CERTIFICATE-----';
const END = '-----END CERTIFICATE-----';

/** curl.se's bundle split at its last certificate: [text without it, its title, its PEM]. */
function lastOf(bundle) {
  const lines = bundle.split(/\r?\n/);
  const end = lines.lastIndexOf(END);
  const begin = lines.lastIndexOf(BEGIN, end);
  // name, ==== rule, then maybe "# Fingerprint" comment lines
  let rule = begin - 1;
  while (lines[rule].startsWith('#')) rule--;
  const title = lines[rule - 1];
  return [lines.slice(0, rule - 1).join('\n') + '\n', title, lines.slice(begin, end + 1).join('\n') + '\n'];
}

let pem;
let title;

step('A certificate pasted into cacert.pem by hand moves to custom', async (k) => {
  const curl = fs.readFileSync(path.join(TEMPLATE, 'stack', 'etc', 'ssl', 'cacert.pem'), 'utf8');
  let rest;
  [rest, title, pem] = lastOf(curl);
  assert.ok(pem.startsWith(BEGIN) && title, 'the template has a curl.se bundle');
  fs.mkdirSync(path.join(ssl, '..', '..', 'bin'), { recursive: true });
  fs.mkdirSync(ssl, { recursive: true });
  fs.writeFileSync(path.join(ssl, 'cacert.pem'), `${rest}\n${pem}`);

  const st = await k.invoke('certificates_state');
  assert.equal(st.rootValid, true);
  assert.equal(st.custom.length, 1);
  assert.equal(st.total, st.upstreamCount + 1);
  assert.ok(st.upstreamDate, 'the Mozilla date is read from the header');
  assert.ok(fs.existsSync(path.join(ssl, 'cacert-upstream.pem')));
  assert.ok(fs.existsSync(path.join(ssl, 'custom', st.custom[0].file)));
});

step('Remove, add back, and skip duplicates', async (k) => {
  let st = await k.invoke('certificates_state');
  const total = st.total;
  st = await k.invoke('remove_certificate', { file: st.custom[0].file });
  assert.equal(st.custom.length, 0);
  assert.equal(st.total, total - 1);
  await assert.rejects(k.invoke('remove_certificate', { file: '..\\cacert.pem' }), /not a certificate file/);

  let r = await k.invoke('add_certificate_text', { pem });
  assert.equal(r.added.length, 1);
  assert.equal(r.state.total, total);
  r = await k.invoke('add_certificate_text', { pem });
  assert.deepEqual(r.added, []);
  assert.match(r.skipped.join(' '), /already added/);

  // one that curl.se already has
  const upstream = fs.readFileSync(path.join(ssl, 'cacert-upstream.pem'), 'utf8');
  const [, , theirs] = lastOf(upstream);
  r = await k.invoke('add_certificate_text', { pem: theirs });
  assert.match(r.skipped.join(' '), /already in curl\.se's bundle/);
  await assert.rejects(k.invoke('add_certificate_text', { pem: 'hello' }), /not a certificate/);
});

step('The page shows the bundle and the certificate', async (k) => {
  await k.go('Certificates');
  await k.waitFor('Your certificates');
  await k.waitFor('added by you');
  const t = await k.text('main');
  assert.match(t, /1 added by you/);
  await k.click('Paste PEM');
  await k.waitFor('One or more certificates');
  await k.shot('certificates');
  await noPageErrors(k, 'Certificates');
});
