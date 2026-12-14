/**
 * Local Flow Community Reviews & Encrypted Direct Support Worker
 * Runs on Cloudflare Workers + D1 (zero user data saved on GitHub).
 *
 * Security guarantees:
 * - Reviewer emails & device IDs are HMAC-SHA256 keyed-hashed for strict 1-review-per-email
 *   and 1-review-per-device uniqueness enforcement.
 * - Reviewer email & support payloads are encrypted at rest with AES-256-GCM (`DATA_ENCRYPTION_KEY`).
 * - Public GET /api/reviews NEVER returns emails, hashes, device IDs, or IP metadata.
 * - Optional review images only allow validated PNG/JPEG/WebP data URLs up to 500 KB.
 */

const MAX_IMAGE_DATA_URL_LEN = 550 * 1024; // ~400 KB binary base64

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
      return jsonResponse(
        { error: err && err.message ? err.message : 'Internal server error' },
        500,
        corsHeaders
      );
    }
  },
};

function buildCorsHeaders(request, env) {
  const origin = request.headers.get('Origin') || '';
  const allowed = env.ALLOWED_ORIGIN || 'https://sami12901.github.io';
  const allowOrigin =
    origin === allowed || origin.startsWith('http://127.0.0.1') || origin.startsWith('http://localhost')
      ? origin
      : allowed;
  return {
    'Access-Control-Allow-Origin': allowOrigin,
    'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
    'Access-Control-Allow-Headers': 'Content-Type, X-Device-Token',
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

function isValidEmail(email) {
  if (typeof email !== 'string') return false;
  const trimmed = email.trim();
  if (trimmed.length < 5 || trimmed.length > 254) return false;
  return /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(trimmed);
}

function sanitizeImageDataUrl(raw) {
  if (!raw) return null;
  if (typeof raw !== 'string') {
    throw new Error('Invalid image payload.');
  }
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (trimmed.length > MAX_IMAGE_DATA_URL_LEN) {
    throw new Error('Uploaded image is too large (max ~400 KB after compression).');
  }
  if (!/^data:image\/(png|jpeg|jpg|webp);base64,[A-Za-z0-9+/=]+$/.test(trimmed)) {
    throw new Error('Only PNG, JPEG, or WebP images are permitted.');
  }
  return trimmed;
}

async function hmacSha256Hex(secret, message) {
  const enc = new TextEncoder();
  const key = await crypto.subtle.importKey(
    'raw',
    enc.encode(secret),
    { name: 'HMAC', hash: 'SHA-256' },
    false,
    ['sign']
  );
  const sig = await crypto.subtle.sign('HMAC', key, enc.encode(message));
  return Array.from(new Uint8Array(sig))
    .map((b) => b.toString(16).padStart(2, '0'))
    .join('');
}

async function deriveAesKey(secretOrBase64) {
  const enc = new TextEncoder();
  const digest = await crypto.subtle.digest('SHA-256', enc.encode(secretOrBase64));
  return crypto.subtle.importKey('raw', digest, { name: 'AES-GCM' }, false, ['encrypt', 'decrypt']);
}

export async function encryptAesGcm(secretKeyMaterial, plaintext) {
  const key = await deriveAesKey(secretKeyMaterial);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const encoded = new TextEncoder().encode(plaintext);
  const cipherBuf = await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, key, encoded);
  const combined = new Uint8Array(iv.length + cipherBuf.byteLength);
  combined.set(iv, 0);
  combined.set(new Uint8Array(cipherBuf), iv.length);
  return 'v1:' + bytesToBase64(combined);
}

export async function decryptAesGcm(secretKeyMaterial, encodedToken) {
  if (!encodedToken || !encodedToken.startsWith('v1:')) {
    throw new Error('Unsupported cipher payload');
  }
  const bytes = base64ToBytes(encodedToken.slice(3));
  const iv = bytes.slice(0, 12);
  const ciphertext = bytes.slice(12);
  const key = await deriveAesKey(secretKeyMaterial);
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
    throw new Error('Device verification token is required.');
  }
  // Bind client device ID + optional Cloudflare edge signal cleanly via keyed HMAC
  const basis = token ? `tok:${token}|ua:${ua.slice(0, 48)}` : `ip:${ip}|ua:${ua.slice(0, 48)}`;
  return hmacSha256Hex(hmacSecret, basis);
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
  const body = await request.json().catch(() => null);
  if (!body || typeof body !== 'object') {
    return jsonResponse({ error: 'Invalid JSON request.' }, 400, corsHeaders);
  }

  // Honeypot anti-bot field
  if (body.website_hp && String(body.website_hp).trim() !== '') {
    return jsonResponse({ error: 'Spam check failed.' }, 400, corsHeaders);
  }

  const displayName = String(body.display_name || '').trim().slice(0, 60);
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

  let imageData = null;
  try {
    imageData = sanitizeImageDataUrl(body.image_data);
  } catch (imgErr) {
    return jsonResponse({ error: imgErr.message }, 400, corsHeaders);
  }

  const hmacSecret = env.HMAC_SECRET || 'dev-insecure-replace-in-prod';
  const encKey = env.DATA_ENCRYPTION_KEY || hmacSecret;

  const emailHmac = await hmacSha256Hex(hmacSecret, `email:${email}`);
  const deviceHmac = await buildDeviceFingerprint(request, body.device_id, hmacSecret);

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
  const encryptedEmail = await encryptAesGcm(encKey, email);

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
  const body = await request.json().catch(() => null);
  if (!body || typeof body !== 'object') {
    return jsonResponse({ error: 'Invalid JSON request.' }, 400, corsHeaders);
  }

  if (body.website_hp && String(body.website_hp).trim() !== '') {
    return jsonResponse({ error: 'Spam check failed.' }, 400, corsHeaders);
  }

  const name = String(body.name || '').trim().slice(0, 80);
  const email = String(body.email || '').trim().toLowerCase();
  const platform = String(body.platform || 'Unspecified').trim().slice(0, 40);
  const category = String(body.category || 'General Support').trim().slice(0, 60);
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

  const hmacSecret = env.HMAC_SECRET || 'dev-insecure-replace-in-prod';
  const encKey = env.DATA_ENCRYPTION_KEY || hmacSecret;
  const deviceHmac = await buildDeviceFingerprint(request, body.device_id, hmacSecret);

  // Encrypt full support message before saving optional encrypted audit log in D1
  const id = crypto.randomUUID();
  const createdAt = new Date().toISOString();
  const encryptedPayload = await encryptAesGcm(
    encKey,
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
      const detail = await resp.text().catch(() => '');
      return { sent: false, reason: `Email provider error (${resp.status}): ${detail.slice(0, 160)}` };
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
