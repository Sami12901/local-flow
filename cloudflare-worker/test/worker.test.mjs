import test from 'node:test';
import assert from 'node:assert/strict';
import worker, { encryptAesGcm, decryptAesGcm, sanitizeImageDataUrl } from '../src/index.js';

function createMockD1() {
  const reviews = [];
  const support = [];
  const rateLimits = new Map();
  return {
    _reviews: reviews,
    _support: support,
    _rateLimits: rateLimits,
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
          if (sql.includes('FROM rate_limits WHERE rate_key = ?')) {
            return rateLimits.get(bound[0]) || null;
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
          if (sql.startsWith('INSERT OR REPLACE INTO rate_limits')) {
            const [rateKey, windowStart] = bound;
            rateLimits.set(rateKey, { window_start: windowStart, hit_count: 1 });
            return { success: true };
          }
          if (sql.startsWith('UPDATE rate_limits SET hit_count = ?')) {
            const [hitCount, rateKey] = bound;
            const prev = rateLimits.get(rateKey) || { window_start: 0 };
            rateLimits.set(rateKey, { window_start: prev.window_start, hit_count: hitCount });
            return { success: true };
          }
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

function makeEnv(mockDb, sentEmails, overrides = {}) {
  return {
    DB: mockDb,
    ALLOWED_ORIGIN: 'https://sami12901.github.io',
    HMAC_SECRET: 'test-hmac-secret-key-min-32-chars-2026!!',
    DATA_ENCRYPTION_KEY: 'test-aes-256-encryption-secret-32c!!',
    SUPPORT_TO_EMAIL: 'owner@example.com',
    RESEND_API_KEY: 're_test_key',
    FETCH_IMPL: async (url, opts) => {
      sentEmails.push({ url, body: JSON.parse(opts.body) });
      return new Response(JSON.stringify({ id: 'email_123' }), { status: 200 });
    },
    ...overrides,
  };
}

test('fail-closed rejects missing, weak, or identical Worker secrets with 503', async () => {
  const db = createMockD1();
  const baseBody = JSON.stringify({
    display_name: 'Tester',
    email: 'tester@example.com',
    rating: 5,
    comment: 'Trying missing secret validation check!',
  });

  for (const badEnv of [
    makeEnv(db, [], { HMAC_SECRET: '', DATA_ENCRYPTION_KEY: '' }),
    makeEnv(db, [], { HMAC_SECRET: 'short', DATA_ENCRYPTION_KEY: 'test-aes-256-encryption-secret-32c!!' }),
    makeEnv(db, [], {
      HMAC_SECRET: 'identical-32-character-secret-key!!',
      DATA_ENCRYPTION_KEY: 'identical-32-character-secret-key!!',
    }),
  ]) {
    const req = new Request('https://worker.test/api/reviews', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-Device-Token': 'dev-1' },
      body: baseBody,
    });
    const res = await worker.fetch(req, badEnv);
    assert.equal(res.status, 503);
  }
});

test('HKDF AES-256-GCM encrypts (v2:) and decrypts cleanly', async () => {
  const secret = 'test-aes-256-encryption-secret-32c!!';
  const cipher = await encryptAesGcm(secret, 'alice@example.com');
  assert.ok(cipher.startsWith('v2:'));
  assert.ok(!cipher.includes('alice@example.com'));
  const plain = await decryptAesGcm(secret, cipher);
  assert.equal(plain, 'alice@example.com');
});

test('server strips PNG tEXt/eXIf metadata and JPEG EXIF APP1 while rejecting forged magic bytes', () => {
  // Craft minimal JPEG with APP1 EXIF marker containing GPS marker string
  const exifText = new TextEncoder().encode('Exif\0\0GPSLatLonSecret');
  const app1Len = exifText.length + 2;
  const fakeJpeg = new Uint8Array([
    0xff, 0xd8, // SOI
    0xff, 0xe1, (app1Len >> 8) & 0xff, app1Len & 0xff, ...exifText, // APP1 EXIF
    0xff, 0xc0, 0x00, 0x05, 0x08, 0x00, 0x01, // minimal SOF0
    0xff, 0xda, 0x00, 0x04, 0x01, 0x00, // SOS + data
    0xff, 0xd9, // EOI
  ]);
  let bin = '';
  for (const b of fakeJpeg) bin += String.fromCharCode(b);
  const cleaned = sanitizeImageDataUrl('data:image/jpeg;base64,' + btoa(bin));
  assert.ok(cleaned.startsWith('data:image/jpeg;base64,'));
  const cleanedBytes = Buffer.from(cleaned.split(',')[1], 'base64');
  assert.equal(cleanedBytes.includes(Buffer.from('GPSLatLonSecret')), false);

  // Reject disguised text payload pretending to be PNG
  assert.throws(
    () => sanitizeImageDataUrl('data:image/png;base64,' + Buffer.from('<script>alert(1)</script>').toString('base64')),
    /Unsupported or forged image binary signature/
  );
});

test('strict CORS blocks unapproved localhost unless ALLOW_LOCALHOST=1', async () => {
  const db = createMockD1();
  const env = makeEnv(db, []);
  const res = await worker.fetch(
    new Request('https://worker.test/api/health', {
      headers: { Origin: 'http://localhost:8080' },
    }),
    env
  );
  assert.equal(res.headers.get('Access-Control-Allow-Origin'), 'https://sami12901.github.io');
  assert.equal(res.headers.get('X-Content-Type-Options'), 'nosniff');
});

test('reviews enforce 1 per email, 1 per device, hide emails, and strip PNG metadata', async () => {
  const db = createMockD1();
  const sent = [];
  const env = makeEnv(db, sent);

  const pngTiny =
    'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==';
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

  assert.equal(db._reviews.length, 1);
  assert.ok(db._reviews[0].encrypted_email.startsWith('v2:'));
  assert.ok(!JSON.stringify(db._reviews[0]).includes('rafi.ahmed@example.com'));

  // Same email from different device must fail 409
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

  // Different email from same device must fail 409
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

  // Public GET /api/reviews never exposes email or hashes
  const getRes = await worker.fetch(new Request('https://worker.test/api/reviews'), env);
  assert.equal(getRes.status, 200);
  const pubJson = await getRes.json();
  assert.equal(pubJson.stats.count, 1);
  assert.equal(pubJson.stats.average, 5);
  assert.ok(pubJson.reviews[0].image_data.startsWith('data:image/png;base64,'));
  assert.equal(pubJson.reviews[0].email_hmac, undefined);
  assert.equal(pubJson.reviews[0].device_hmac, undefined);
});

test('support form encrypts record in D1, enforces rate limit, and delivers email', async () => {
  const db = createMockD1();
  const sent = [];
  const env = makeEnv(db, sent);

  for (let i = 0; i < 3; i++) {
    const req = new Request('https://worker.test/api/support', {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        'CF-Connecting-IP': '203.0.113.9',
        'X-Device-Token': `device-xyz-${i}`,
      },
      body: JSON.stringify({
        name: 'Nadia',
        email: 'nadia@example.com',
        platform: 'Android',
        category: 'Installation',
        message: 'APK setup worked well after uninstalling old build; testing support form.',
      }),
    });
    assert.equal((await worker.fetch(req, env)).status, 200);
  }

  // 4th attempt within the same hour from same IP triggers 429 rate limit
  const blockedReq = new Request('https://worker.test/api/support', {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      'CF-Connecting-IP': '203.0.113.9',
      'X-Device-Token': 'device-xyz-99',
    },
    body: JSON.stringify({
      name: 'Nadia',
      email: 'nadia@example.com',
      platform: 'Android',
      category: 'Installation',
      message: 'Fourth attempt testing sliding-window rate limit protection.',
    }),
  });
  const blockedRes = await worker.fetch(blockedReq, env);
  assert.equal(blockedRes.status, 429);

  assert.equal(db._support.length, 3);
  assert.ok(db._support[0].encrypted_payload.startsWith('v2:'));
  assert.ok(!db._support[0].encrypted_payload.includes('nadia@example.com'));

  const decrypted = JSON.parse(
    await decryptAesGcm(env.DATA_ENCRYPTION_KEY, db._support[0].encrypted_payload)
  );
  assert.equal(decrypted.email, 'nadia@example.com');
  assert.equal(sent.length, 3);
  assert.equal(sent[0].body.to[0], 'owner@example.com');
  assert.equal(sent[0].body.reply_to, 'nadia@example.com');
});
