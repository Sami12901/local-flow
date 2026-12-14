import test from 'node:test';
import assert from 'node:assert/strict';
import worker, { encryptAesGcm, decryptAesGcm } from '../src/index.js';

function createMockD1() {
  const reviews = [];
  const support = [];
  return {
    _reviews: reviews,
    _support: support,
    prepare(sql) {
      let bound = [];
      const stmt = {
        bind(...args) {
          bound = args;
          return stmt;
        },
        async first() {
          if (sql.includes('FROM reviews WHERE email_hmac = ? OR device_hmac = ?')) {
            const [emailHmac, deviceHmac] = bound;
            return reviews.find((r) => r.email_hmac === emailHmac || r.device_hmac === deviceHmac) || null;
          }
          return null;
        },
        async all() {
          if (sql.includes('FROM reviews')) {
            const ordered = [...reviews].sort((a, b) => b.created_at.localeCompare(a.created_at));
            return {
              results: ordered.map((r) => ({
                id: r.id,
                display_name: r.display_name,
                rating: r.rating,
                comment: r.comment,
                image_data: r.image_data,
                verified_email: r.verified_email,
                created_at: r.created_at,
              })),
            };
          }
          return { results: [] };
        },
        async run() {
          if (sql.startsWith('INSERT INTO reviews')) {
            const [id, display_name, rating, comment, image_data, email_hmac, device_hmac, encrypted_email, created_at] =
              bound;
            if (reviews.some((r) => r.email_hmac === email_hmac || r.device_hmac === device_hmac)) {
              throw new Error('UNIQUE constraint failed');
            }
            reviews.push({
              id,
              display_name,
              rating,
              comment,
              image_data,
              email_hmac,
              device_hmac,
              encrypted_email,
              verified_email: 1,
              created_at,
            });
            return { success: true };
          }
          if (sql.startsWith('INSERT INTO support_requests')) {
            const [id, encrypted_payload, device_hmac, category, platform, created_at] = bound;
            support.push({ id, encrypted_payload, device_hmac, category, platform, created_at });
            return { success: true };
          }
          return { success: true };
        },
      };
      return stmt;
    },
  };
}

function makeEnv(mockDb, sentEmails) {
  return {
    DB: mockDb,
    ALLOWED_ORIGIN: 'https://sami12901.github.io',
    HMAC_SECRET: 'test-hmac-secret-key-2026',
    DATA_ENCRYPTION_KEY: 'test-aes-256-encryption-secret-key',
    SUPPORT_TO_EMAIL: 'owner@example.com',
    RESEND_API_KEY: 're_test_key',
    FETCH_IMPL: async (url, opts) => {
      sentEmails.push({ url, body: JSON.parse(opts.body) });
      return new Response(JSON.stringify({ id: 'email_123' }), { status: 200 });
    },
  };
}

test('AES-256-GCM encrypts and decrypts user email & support payloads cleanly', async () => {
  const cipher = await encryptAesGcm('secret-key-material', 'alice@example.com');
  assert.ok(cipher.startsWith('v1:'));
  assert.ok(!cipher.includes('alice@example.com'));
  const plain = await decryptAesGcm('secret-key-material', cipher);
  assert.equal(plain, 'alice@example.com');
});

test('reviews enforce 1 per email, 1 per device, hide emails, and support valid images', async () => {
  const db = createMockD1();
  const sent = [];
  const env = makeEnv(db, sent);

  // Valid review with compressed PNG data URL
  const pngTiny = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
  const req1 = new Request('https://worker.test/api/reviews', {
    method: 'POST',
    headers: {
      'Origin': 'https://sami12901.github.io',
      'Content-Type': 'application/json',
      'X-Device-Token': 'device-aaa-111',
      'User-Agent': 'TestBrowser/1.0',
    },
    body: JSON.stringify({
      display_name: 'Rafi Ahmed',
      email: 'Rafi.Ahmed@Example.com',
      rating: 5,
      comment: 'Super fast offline Whisper dictation on Windows!',
      image_data: pngTiny,
    }),
  });
  const res1 = await worker.fetch(req1, env);
  assert.equal(res1.status, 201);
  const body1 = await res1.json();
  assert.equal(body1.review.display_name, 'Rafi Ahmed');
  assert.equal(body1.review.verified_email, true);
  assert.equal(body1.review.email, undefined);

  // Confirm stored email is encrypted + hashed in D1 (never plaintext)
  assert.equal(db._reviews.length, 1);
  assert.ok(db._reviews[0].encrypted_email.startsWith('v1:'));
  assert.ok(!JSON.stringify(db._reviews[0]).includes('rafi.ahmed@example.com'));

  // Same email from DIFFERENT device must fail 409
  const reqSameEmail = new Request('https://worker.test/api/reviews', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Device-Token': 'device-bbb-222' },
    body: JSON.stringify({
      display_name: 'Rafi Again',
      email: 'rafi.ahmed@example.com',
      rating: 4,
      comment: 'Trying a second review from a different browser.',
    }),
  });
  assert.equal((await worker.fetch(reqSameEmail, env)).status, 409);

  // DIFFERENT email from SAME device must fail 409
  const reqSameDevice = new Request('https://worker.test/api/reviews', {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      'X-Device-Token': 'device-aaa-111',
      'User-Agent': 'TestBrowser/1.0',
    },
    body: JSON.stringify({
      display_name: 'Other User',
      email: 'second@example.com',
      rating: 5,
      comment: 'Trying a second review on the same device.',
    }),
  });
  assert.equal((await worker.fetch(reqSameDevice, env)).status, 409);

  // Reject unsafe SVG image XSS attempt
  const reqSvg = new Request('https://worker.test/api/reviews', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Device-Token': 'device-ccc-333' },
    body: JSON.stringify({
      display_name: 'Tester',
      email: 'tester@example.com',
      rating: 5,
      comment: 'Testing SVG upload blocking cleanly.',
      image_data: 'data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=',
    }),
  });
  assert.equal((await worker.fetch(reqSvg, env)).status, 400);

  // Public GET /api/reviews returns review + image without exposing email or hashes
  const getRes = await worker.fetch(new Request('https://worker.test/api/reviews'), env);
  assert.equal(getRes.status, 200);
  const pubJson = await getRes.json();
  assert.equal(pubJson.stats.count, 1);
  assert.equal(pubJson.stats.average, 5);
  assert.equal(pubJson.reviews[0].image_data, pngTiny);
  assert.equal(pubJson.reviews[0].email_hmac, undefined);
  assert.equal(pubJson.reviews[0].device_hmac, undefined);
});

test('support form encrypts record in D1 and delivers direct email with reply_to', async () => {
  const db = createMockD1();
  const sent = [];
  const env = makeEnv(db, sent);

  const req = new Request('https://worker.test/api/support', {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      'X-Device-Token': 'device-xyz-999',
    },
    body: JSON.stringify({
      name: 'Nadia',
      email: 'nadia@example.com',
      platform: 'Android',
      category: 'Installation',
      message: 'APK setup worked well after uninstalling old build; testing support form.',
    }),
  });
  const res = await worker.fetch(req, env);
  assert.equal(res.status, 200);
  assert.equal(db._support.length, 1);
  assert.ok(db._support[0].encrypted_payload.startsWith('v1:'));
  assert.ok(!db._support[0].encrypted_payload.includes('nadia@example.com'));

  // Decrypted payload matches original ticket
  const decrypted = JSON.parse(
    await decryptAesGcm(env.DATA_ENCRYPTION_KEY, db._support[0].encrypted_payload)
  );
  assert.equal(decrypted.email, 'nadia@example.com');

  // Verify email dispatch sent directly to owner with user reply_to
  assert.equal(sent.length, 1);
  assert.equal(sent[0].body.to[0], 'owner@example.com');
  assert.equal(sent[0].body.reply_to, 'nadia@example.com');
});
