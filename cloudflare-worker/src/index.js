/**
 * Local Flow Community Reviews & Encrypted Direct Support Worker
 * Runs on Cloudflare Workers + D1 (zero user data saved on GitHub).
 *
 * Security guarantees:
 * - Fail-closed cryptographic secrets (`HMAC_SECRET`, `DATA_ENCRYPTION_KEY`, min 32 chars, distinct).
 * - Domain-separated HKDF-SHA256 key derivation (`localflow-hmac-v1`, `localflow-aes-gcm-v1`).
 * - Reviewer email & support payloads encrypted at rest with AES-256-GCM (`v2:` envelope).
 * - Public GET /api/reviews NEVER returns emails, hashes, device IDs, or IP metadata.
 * - Images verified by decoded binary magic bytes and stripped of EXIF/XMP/IPTC/COM chunks server-side.
 * - Strict Origin CORS + sliding-window IP/device rate limiting.
 */

const MAX_IMAGE_DATA_URL_LEN = 550 * 1024;
const MAX_IMAGE_BINARY_BYTES = 360 * 1024;
const MAX_REVIEW_BODY_BYTES = 540 * 1024;
const MAX_SUPPORT_BODY_BYTES = 32 * 1024;
const HKDF_SALT = 'local-flow-cloudflare-d1-salt-v1';

class HttpError extends Error {
  constructor(status, message, extraHeaders = null) {
    super(message);
    this.status = status;
    this.extraHeaders = extraHeaders;
  }
}

export default {
  async fetch(request, env) {
    const corsHeaders = buildCorsHeaders(request, env);

    if (request.method === 'OPTIONS') {
      return new Response(null, { status: 204, headers: corsHeaders });
    }

    const url = new URL(request.url);
    try {
      if (url.pathname === '/api/health' && request.method === 'GET') {
        return jsonResponse({ ok: true, service: 'local-flow-api' }, 200, corsHeaders);
      }
      if (url.pathname === '/api/reviews' && request.method === 'GET') {
        return await handleListReviews(env, corsHeaders);
      }
      if (url.pathname === '/api/reviews' && request.method === 'POST') {
        return await handleCreateReview(request, env, corsHeaders);
      }
      if (url.pathname === '/api/support' && request.method === 'POST') {
        return await handleSupportEmail(request, env, corsHeaders);
      }
      return jsonResponse({ error: 'Not found' }, 404, corsHeaders);
    } catch (err) {
      if (err instanceof HttpError) {
        return jsonResponse(
          { error: err.message },
          err.status,
          { ...corsHeaders, ...(err.extraHeaders || {}) }
        );
      }
      return jsonResponse({ error: 'Internal server error' }, 500, corsHeaders);
    }
  },
};

function buildCorsHeaders(request, env) {
  const origin = request.headers.get('Origin') || '';
  const allowed = env.ALLOWED_ORIGIN || 'https://sami12901.github.io';
  const allowLocalhost = env.ALLOW_LOCALHOST === '1' || env.ALLOW_LOCALHOST === 'true';
  const isLocalOrigin =
    allowLocalhost &&
    (origin.startsWith('http://127.0.0.1:') ||
      origin === 'http://127.0.0.1' ||
      origin.startsWith('http://localhost:') ||
      origin === 'http://localhost');
  const allowOrigin = origin === allowed || isLocalOrigin ? origin : allowed;
  return {
    'Access-Control-Allow-Origin': allowOrigin,
    'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
    'Access-Control-Allow-Headers': 'Content-Type, X-Device-Token',
    'X-Content-Type-Options': 'nosniff',
    'X-Frame-Options': 'DENY',
    'Referrer-Policy': 'no-referrer',
    'Vary': 'Origin',
  };
}

function jsonResponse(payload, status, extraHeaders) {
  return new Response(JSON.stringify(payload), {
    status,
    headers: {
      'Content-Type': 'application/json; charset=utf-8',
      'Cache-Control': 'no-store',
      ...(extraHeaders || {}),
    },
  });
}

function requireCryptoSecrets(env) {
  const hmacSecret = typeof env.HMAC_SECRET === 'string' ? env.HMAC_SECRET : '';
  const encSecret = typeof env.DATA_ENCRYPTION_KEY === 'string' ? env.DATA_ENCRYPTION_KEY : '';
  if (hmacSecret.length < 32 || encSecret.length < 32 || hmacSecret === encSecret) {
    throw new HttpError(
      503,
      'Server encryption configuration is incomplete. Contact administrator.'
    );
  }
  return { hmacSecret, encSecret };
}

async function readJsonBounded(request, maxBytes) {
  const contentLenHeader = Number(request.headers.get('Content-Length') || 0);
  if (Number.isFinite(contentLenHeader) && contentLenHeader > maxBytes) {
    throw new HttpError(413, 'Request payload exceeds maximum allowed size.');
  }
  const rawText = await request.text();
  if (new TextEncoder().encode(rawText).byteLength > maxBytes) {
    throw new HttpError(413, 'Request payload exceeds maximum allowed size.');
  }
  try {
    const parsed = JSON.parse(rawText);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
      throw new HttpError(400, 'Invalid JSON request.');
    }
    return parsed;
  } catch (err) {
    if (err instanceof HttpError) throw err;
    throw new HttpError(400, 'Invalid JSON request.');
  }
}

function isValidEmail(email) {
  if (typeof email !== 'string') return false;
  const trimmed = email.trim();
  if (trimmed.length < 5 || trimmed.length > 254 || /[\r\n\0]/.test(trimmed)) return false;
  return /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(trimmed);
}

function stripHeaderCtl(str) {
  return String(str || '').replace(/[\r\n\0]+/g, ' ').trim();
}

/**
 * Decodes data URL base64, validates binary magic signature (PNG / JPEG / WebP),
 * and strips EXIF/XMP/IPTC/COM/tEXt metadata chunks server-side so callers bypassing
 * the browser UI cannot store GPS coordinates or camera metadata.
 */
export function sanitizeImageDataUrl(raw) {
  if (!raw) return null;
  if (typeof raw !== 'string') {
    throw new HttpError(400, 'Invalid image payload.');
  }
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (trimmed.length > MAX_IMAGE_DATA_URL_LEN) {
    throw new HttpError(400, 'Uploaded image is too large (max ~360 KB binary).');
  }
  const match = /^data:image\/(png|jpeg|jpg|webp);base64,([A-Za-z0-9+/]+={0,2})$/.exec(trimmed);
  if (!match) {
    throw new HttpError(400, 'Only PNG, JPEG, or WebP images are permitted.');
  }

  let bytes;
  try {
    bytes = base64ToBytes(match[2]);
  } catch {
    throw new HttpError(400, 'Malformed base64 image payload.');
  }

  if (bytes.length < 16 || bytes.length > MAX_IMAGE_BINARY_BYTES) {
    throw new HttpError(400, 'Image binary size out of allowed bounds.');
  }

  if (isPng(bytes)) {
    const cleanPng = stripPngMetadata(bytes);
    return 'data:image/png;base64,' + bytesToBase64(cleanPng);
  }
  if (isJpeg(bytes)) {
    const cleanJpeg = stripJpegMetadata(bytes);
    return 'data:image/jpeg;base64,' + bytesToBase64(cleanJpeg);
  }
  if (isWebp(bytes)) {
    const cleanWebp = stripWebpMetadata(bytes);
    return 'data:image/webp;base64,' + bytesToBase64(cleanWebp);
  }

  throw new HttpError(400, 'Unsupported or forged image binary signature.');
}

function isPng(bytes) {
  const sig = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  if (bytes.length < 33) return false;
  return sig.every((v, i) => bytes[i] === v);
}

function stripPngMetadata(bytes) {
  const out = [bytes.slice(0, 8)];
  const strippedTypes = new Set(['eXIf', 'tEXt', 'zTXt', 'iTXt', 'tIME', 'pHYs']);
  let offset = 8;
  let sawIhdr = false;
  let sawIend = false;

  while (offset + 12 <= bytes.length) {
    const len =
      ((bytes[offset] << 24) >>> 0) |
      (bytes[offset + 1] << 16) |
      (bytes[offset + 2] << 8) |
      bytes[offset + 3];
    const type = String.fromCharCode(
      bytes[offset + 4],
      bytes[offset + 5],
      bytes[offset + 6],
      bytes[offset + 7]
    );
    const totalChunk = 12 + len;
    if (offset + totalChunk > bytes.length) {
      throw new HttpError(400, 'Corrupt PNG image structure.');
    }
    if (!sawIhdr) {
      if (type !== 'IHDR') throw new HttpError(400, 'Invalid PNG header.');
      sawIhdr = true;
    }
    if (!strippedTypes.has(type)) {
      out.push(bytes.slice(offset, offset + totalChunk));
    }
    offset += totalChunk;
    if (type === 'IEND') {
      sawIend = true;
      break;
    }
  }
  if (!sawIhdr || !sawIend) {
    throw new HttpError(400, 'Incomplete PNG image.');
  }
  return concatUint8(out);
}

function isJpeg(bytes) {
  return bytes.length >= 4 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff;
}

function stripJpegMetadata(bytes) {
  const parts = [bytes.slice(0, 2)]; // SOI 0xFF 0xD8
  let i = 2;
  let sawSos = false;

  while (i < bytes.length) {
    if (bytes[i] !== 0xff) {
      throw new HttpError(400, 'Malformed JPEG marker stream.');
    }
    while (i < bytes.length && bytes[i] === 0xff) i += 1;
    if (i >= bytes.length) break;
    const marker = bytes[i];
    i += 1;

    // EOI or standalone RST/TEM markers
    if (marker === 0xd9) {
      parts.push(new Uint8Array([0xff, 0xd9]));
      return concatUint8(parts);
    }
    if (marker === 0x00 || (marker >= 0xd0 && marker <= 0xd8)) {
      parts.push(new Uint8Array([0xff, marker]));
      continue;
    }

    if (i + 2 > bytes.length) {
      throw new HttpError(400, 'Truncated JPEG segment.');
    }
    const segLen = (bytes[i] << 8) | bytes[i + 1];
    if (segLen < 2 || i + segLen > bytes.length) {
      throw new HttpError(400, 'Invalid JPEG segment length.');
    }

    // SOS (0xDA): copy scan header + entropy stream until end
    if (marker === 0xda) {
      sawSos = true;
      parts.push(new Uint8Array([0xff, marker]));
      parts.push(bytes.slice(i));
      return concatUint8(parts);
    }

    // Strip APP1..APP15 (0xE1..0xEF, includes EXIF/XMP/IPTC/ICC) and COM (0xFE)
    const isMetadataMarker = (marker >= 0xe1 && marker <= 0xef) || marker === 0xfe;
    if (!isMetadataMarker) {
      parts.push(new Uint8Array([0xff, marker]));
      parts.push(bytes.slice(i, i + segLen));
    }
    i += segLen;
  }

  if (!sawSos) {
    throw new HttpError(400, 'Incomplete JPEG image.');
  }
  return concatUint8(parts);
}

function isWebp(bytes) {
  if (bytes.length < 16) return false;
  return (
    bytes[0] === 0x52 && // R
    bytes[1] === 0x49 && // I
    bytes[2] === 0x46 && // F
    bytes[3] === 0x46 && // F
    bytes[8] === 0x57 && // W
    bytes[9] === 0x45 && // E
    bytes[10] === 0x42 && // B
    bytes[11] === 0x50 // P
  );
}

function stripWebpMetadata(bytes) {
  const chunks = [];
  let offset = 12;
  let bodySize = 0;

  while (offset + 8 <= bytes.length) {
    const fourcc = String.fromCharCode(
      bytes[offset],
      bytes[offset + 1],
      bytes[offset + 2],
      bytes[offset + 3]
    );
    const size =
      bytes[offset + 4] |
      (bytes[offset + 5] << 8) |
      (bytes[offset + 6] << 16) |
      ((bytes[offset + 7] << 24) >>> 0);
    const paddedSize = size + (size % 2);
    const total = 8 + paddedSize;
    if (offset + 8 + size > bytes.length) {
      throw new HttpError(400, 'Corrupt WebP chunk layout.');
    }

    if (fourcc !== 'EXIF' && fourcc !== 'XMP ') {
      const sliceEnd = Math.min(offset + total, bytes.length);
      const chunk = new Uint8Array(sliceEnd - offset);
      chunk.set(bytes.slice(offset, sliceEnd));
      if (fourcc === 'VP8X' && chunk.length >= 12) {
        // Clear EXIF (bit 3: 0x08) and XMP (bit 2: 0x04) feature flags
        chunk[8] = chunk[8] & ~0x0c;
      }
      chunks.push(chunk);
      bodySize += chunk.length;
    }
    offset += total;
  }

  const header = new Uint8Array(12);
  header.set([0x52, 0x49, 0x46, 0x46], 0);
  const riffSize = 4 + bodySize;
  header[4] = riffSize & 0xff;
  header[5] = (riffSize >>> 8) & 0xff;
  header[6] = (riffSize >>> 16) & 0xff;
  header[7] = (riffSize >>> 24) & 0xff;
  header.set([0x57, 0x45, 0x42, 0x50], 8);
  return concatUint8([header, ...chunks]);
}

function concatUint8(arrays) {
  const total = arrays.reduce((acc, a) => acc + a.length, 0);
  const out = new Uint8Array(total);
  let pos = 0;
  for (const a of arrays) {
    out.set(a, pos);
    pos += a.length;
  }
  return out;
}

async function deriveHkdfBits(secretStr, infoLabel) {
  const enc = new TextEncoder();
  const baseKey = await crypto.subtle.importKey(
    'raw',
    enc.encode(secretStr),
    'HKDF',
    false,
    ['deriveBits']
  );
  return crypto.subtle.deriveBits(
    {
      name: 'HKDF',
      hash: 'SHA-256',
      salt: enc.encode(HKDF_SALT),
      info: enc.encode(infoLabel),
    },
    baseKey,
    256
  );
}

async function hmacSha256Hex(secret, message) {
  const enc = new TextEncoder();
  const keyBits = await deriveHkdfBits(secret, 'localflow-hmac-v1');
  const key = await crypto.subtle.importKey(
    'raw',
    keyBits,
    { name: 'HMAC', hash: 'SHA-256' },
    false,
    ['sign']
  );
  const sig = await crypto.subtle.sign('HMAC', key, enc.encode(message));
  return Array.from(new Uint8Array(sig))
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

async function deriveAesKeyHkdf(secretKeyMaterial) {
  const keyBits = await deriveHkdfBits(secretKeyMaterial, 'localflow-aes-gcm-v1');
  return crypto.subtle.importKey('raw', keyBits, { name: 'AES-GCM' }, false, ['encrypt', 'decrypt']);
}

async function deriveLegacyAesKeyV1(secretKeyMaterial) {
  const enc = new TextEncoder();
  const digest = await crypto.subtle.digest('SHA-256', enc.encode(secretKeyMaterial));
  return crypto.subtle.importKey('raw', digest, { name: 'AES-GCM' }, false, ['encrypt', 'decrypt']);
}

export async function encryptAesGcm(secretKeyMaterial, plaintext) {
  if (typeof secretKeyMaterial !== 'string' || secretKeyMaterial.length < 32) {
    throw new Error('DATA_ENCRYPTION_KEY must be at least 32 characters');
  }
  const key = await deriveAesKeyHkdf(secretKeyMaterial);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const encoded = new TextEncoder().encode(plaintext);
  const cipherBuf = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, key, encoded);
  const combined = new Uint8Array(iv.length + cipherBuf.byteLength);
  combined.set(iv, 0);
  combined.set(new Uint8Array(cipherBuf), iv.length);
  return 'v2:' + bytesToBase64(combined);
}

export async function decryptAesGcm(secretKeyMaterial, encodedToken) {
  if (!encodedToken || (!encodedToken.startsWith('v2:') && !encodedToken.startsWith('v1:'))) {
    throw new Error('Unsupported cipher payload');
  }
  const isV2 = encodedToken.startsWith('v2:');
  const bytes = base64ToBytes(encodedToken.slice(3));
  const iv = bytes.slice(0, 12);
  const ciphertext = bytes.slice(12);
  const key = isV2
    ? await deriveAesKeyHkdf(secretKeyMaterial)
    : await deriveLegacyAesKeyV1(secretKeyMaterial);
  const plainBuf = await crypto.subtle.decrypt({ name: 'AES-GCM', iv }, key, ciphertext);
  return new TextDecoder().decode(plainBuf);
}

function bytesToBase64(bytes) {
  let bin = '';
  for (let i = 0; i < bytes.length; i += 1) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin);
}

function base64ToBytes(b64) {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

async function buildDeviceFingerprint(request, bodyDeviceId, hmacSecret) {
  const token = (request.headers.get('X-Device-Token') || bodyDeviceId || '').trim();
  const ip = request.headers.get('CF-Connecting-IP') || '';
  const ua = request.headers.get('User-Agent') || '';
  if (!token && !ip) {
    throw new HttpError(400, 'Device verification token is required.');
  }
  const basis = token ? `tok:${token}|ua:${ua.slice(0, 48)}` : `ip:${ip}|ua:${ua.slice(0, 48)}`;
  return hmacSha256Hex(hmacSecret, basis);
}

async function enforceRateLimit(env, scope, request, deviceHmac, hmacSecret, limit, windowSec) {
  const ip = request.headers.get('CF-Connecting-IP') || '';
  const subject = ip ? `ip:${ip}` : `dev:${deviceHmac}`;
  const rateKey = await hmacSha256Hex(hmacSecret, `rl:${scope}:${subject}`);
  const nowSec = Math.floor(Date.now() / 1000);

  const row = await env.DB.prepare(
    `SELECT window_start, hit_count FROM rate_limits WHERE rate_key = ? LIMIT 1`
  )
    .bind(rateKey)
    .first()
    .catch(() => null);

  if (!row || nowSec - Number(row.window_start || 0) >= windowSec) {
    await env.DB.prepare(
      `INSERT OR REPLACE INTO rate_limits (rate_key, window_start, hit_count) VALUES (?, ?, 1)`
    )
      .bind(rateKey, nowSec)
      .run()
      .catch(() => null);
    return;
  }

  const nextCount = Number(row.hit_count || 0) + 1;
  if (nextCount > limit) {
    const retryAfter = Math.max(1, windowSec - (nowSec - Number(row.window_start || nowSec)));
    throw new HttpError(
      429,
      'Too many requests from this network/device. Please wait and try again.',
      { 'Retry-After': String(retryAfter) }
    );
  }

  await env.DB.prepare(`UPDATE rate_limits SET hit_count = ? WHERE rate_key = ?`)
    .bind(nextCount, rateKey)
    .run()
    .catch(() => null);
}

async function handleListReviews(env, corsHeaders) {
  const { results } = await env.DB.prepare(
    `SELECT id, display_name, rating, comment, image_data, verified_email, created_at
     FROM reviews
     ORDER BY created_at DESC
     LIMIT 60`
  ).all();

  const rows = Array.isArray(results) ? results : [];
  const count = rows.length;
  const average =
    count > 0
      ? Number((rows.reduce((sum, r) => sum + Number(r.rating || 0), 0) / count).toFixed(1))
      : 0;

  return jsonResponse(
    {
      reviews: rows.map((r) => ({
        id: r.id,
        display_name: r.display_name,
        rating: Number(r.rating),
        comment: r.comment,
        image_data: r.image_data || null,
        verified_email: Boolean(r.verified_email),
        created_at: r.created_at,
      })),
      stats: { count, average },
    },
    200,
    corsHeaders
  );
}

async function handleCreateReview(request, env, corsHeaders) {
  const { hmacSecret, encSecret } = requireCryptoSecrets(env);
  const body = await readJsonBounded(request, MAX_REVIEW_BODY_BYTES);

  if (body.website_hp && String(body.website_hp).trim() !== '') {
    return jsonResponse({ error: 'Spam check failed.' }, 400, corsHeaders);
  }

  const displayName = stripHeaderCtl(body.display_name || '').slice(0, 60);
  const email = String(body.email || '').trim().toLowerCase();
  const comment = String(body.comment || '').trim().slice(0, 1200);
  const rating = Number(body.rating);

  if (displayName.length < 2) {
    return jsonResponse({ error: 'Please enter your name (at least 2 characters).' }, 400, corsHeaders);
  }
  if (!isValidEmail(email)) {
    return jsonResponse({ error: 'Please enter a valid email address for local verification.' }, 400, corsHeaders);
  }
  if (!Number.isInteger(rating) || rating < 1 || rating > 5) {
    return jsonResponse({ error: 'Please select a star rating between 1 and 5.' }, 400, corsHeaders);
  }
  if (comment.length < 8) {
    return jsonResponse({ error: 'Please write at least 8 characters in your review.' }, 400, corsHeaders);
  }

  const imageData = sanitizeImageDataUrl(body.image_data);
  const emailHmac = await hmacSha256Hex(hmacSecret, `email:${email}`);
  const deviceHmac = await buildDeviceFingerprint(request, body.device_id, hmacSecret);

  await enforceRateLimit(env, 'review', request, deviceHmac, hmacSecret, 5, 3600);

  const existing = await env.DB.prepare(
    `SELECT id FROM reviews WHERE email_hmac = ? OR device_hmac = ? LIMIT 1`
  )
    .bind(emailHmac, deviceHmac)
    .first();

  if (existing) {
    return jsonResponse(
      {
        error:
          'Only one review per email and per device is allowed. This device or email has already submitted a review.',
      },
      409,
      corsHeaders
    );
  }

  const id = crypto.randomUUID();
  const createdAt = new Date().toISOString();
  const encryptedEmail = await encryptAesGcm(encSecret, email);

  try {
    await env.DB.prepare(
      `INSERT INTO reviews (
        id, display_name, rating, comment, image_data,
        email_hmac, device_hmac, encrypted_email, verified_email, created_at
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?)`
    )
      .bind(id, displayName, rating, comment, imageData, emailHmac, deviceHmac, encryptedEmail, createdAt)
      .run();
  } catch (dbErr) {
    const msg = String(dbErr && dbErr.message ? dbErr.message : dbErr);
    if (/unique/i.test(msg)) {
      return jsonResponse(
        { error: 'Only one review per email and per device is allowed.' },
        409,
        corsHeaders
      );
    }
    throw dbErr;
  }

  return jsonResponse(
    {
      ok: true,
      review: {
        id,
        display_name: displayName,
        rating,
        comment,
        image_data: imageData,
        verified_email: true,
        created_at: createdAt,
      },
    },
    201,
    corsHeaders
  );
}

async function handleSupportEmail(request, env, corsHeaders) {
  const { hmacSecret, encSecret } = requireCryptoSecrets(env);
  const body = await readJsonBounded(request, MAX_SUPPORT_BODY_BYTES);

  if (body.website_hp && String(body.website_hp).trim() !== '') {
    return jsonResponse({ error: 'Spam check failed.' }, 400, corsHeaders);
  }

  const name = stripHeaderCtl(body.name || '').slice(0, 80);
  const email = String(body.email || '').trim().toLowerCase();
  const platform = stripHeaderCtl(body.platform || 'Unspecified').slice(0, 40);
  const category = stripHeaderCtl(body.category || 'General Support').slice(0, 60);
  const message = String(body.message || '').trim().slice(0, 4000);

  if (name.length < 2) {
    return jsonResponse({ error: 'Please enter your name.' }, 400, corsHeaders);
  }
  if (!isValidEmail(email)) {
    return jsonResponse({ error: 'Please enter a valid email so we can reply to you.' }, 400, corsHeaders);
  }
  if (message.length < 10) {
    return jsonResponse({ error: 'Please describe your issue (at least 10 characters).' }, 400, corsHeaders);
  }

  const deviceHmac = await buildDeviceFingerprint(request, body.device_id, hmacSecret);
  await enforceRateLimit(env, 'support', request, deviceHmac, hmacSecret, 3, 3600);

  const id = crypto.randomUUID();
  const createdAt = new Date().toISOString();
  const encryptedPayload = await encryptAesGcm(
    encSecret,
    JSON.stringify({ name, email, platform, category, message, createdAt })
  );

  await env.DB.prepare(
    `INSERT INTO support_requests (id, encrypted_payload, device_hmac, category, platform, created_at)
     VALUES (?, ?, ?, ?, ?, ?)`
  )
    .bind(id, encryptedPayload, deviceHmac, category, platform, createdAt)
    .run();

  const dispatched = await deliverSupportEmail(env, { id, name, email, platform, category, message });
  if (!dispatched.sent) {
    return jsonResponse(
      {
        error:
          dispatched.reason ||
          'Support email relay is not configured yet on the Worker (missing RESEND_API_KEY / WEB3FORMS_ACCESS_KEY).',
      },
      503,
      corsHeaders
    );
  }

  return jsonResponse(
    {
      ok: true,
      ticket_id: id,
      message: 'Your message has been encrypted and delivered directly to support.',
    },
    200,
    corsHeaders
  );
}

async function deliverSupportEmail(env, ticket) {
  const fetchImpl = env.FETCH_IMPL || fetch;
  const toEmail = env.SUPPORT_TO_EMAIL || '';

  if (env.RESEND_API_KEY && toEmail) {
    const resp = await fetchImpl('https://api.resend.com/emails', {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${env.RESEND_API_KEY}`,
        'Content-Type': 'application/json',
      },
      body: JSON.stringify({
        from: env.SUPPORT_FROM_EMAIL || 'Local Flow Support <onboarding@resend.dev>',
        to: [toEmail],
        reply_to: ticket.email,
        subject: `[Local Flow ${ticket.category}] ${ticket.platform} — from ${ticket.name}`,
        text:
          `Ticket ID: ${ticket.id}\n` +
          `From: ${ticket.name} <${ticket.email}>\n` +
          `Platform: ${ticket.platform}\n` +
          `Category: ${ticket.category}\n\n` +
          `Message:\n${ticket.message}\n`,
      }),
    });
    if (!resp.ok) {
      return { sent: false, reason: `Email provider error (${resp.status}).` };
    }
    return { sent: true };
  }

  if (env.WEB3FORMS_ACCESS_KEY) {
    const resp = await fetchImpl('https://api.web3forms.com/submit', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
      body: JSON.stringify({
        access_key: env.WEB3FORMS_ACCESS_KEY,
        subject: `[Local Flow ${ticket.category}] ${ticket.platform} — ${ticket.name}`,
        from_name: ticket.name,
        email: ticket.email,
        replyto: ticket.email,
        message: `Ticket ID: ${ticket.id}\nPlatform: ${ticket.platform}\nCategory: ${ticket.category}\n\n${ticket.message}`,
      }),
    });
    const resJson = await resp.json().catch(() => null);
    if (!resp.ok || !resJson || !resJson.success) {
      return { sent: false, reason: 'Web3Forms delivery failed.' };
    }
    return { sent: true };
  }

  return { sent: false, reason: 'No email delivery secret configured.' };
}
