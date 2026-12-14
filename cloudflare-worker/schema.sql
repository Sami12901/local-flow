-- Local Flow Encrypted Reviews & Support Backend (Cloudflare D1 / SQLite)
-- Zero plaintext emails, IPs, or device tokens are exposed on public read endpoints,
-- and NO user data is ever written to GitHub.

CREATE TABLE IF NOT EXISTS reviews (
    id TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    rating INTEGER NOT NULL CHECK (rating >= 1 AND rating <= 5),
    comment TEXT NOT NULL,
    image_data TEXT,
    email_hmac TEXT NOT NULL UNIQUE,
    device_hmac TEXT NOT NULL UNIQUE,
    encrypted_email TEXT NOT NULL,
    verified_email INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_reviews_created_at ON reviews(created_at DESC);

CREATE TABLE IF NOT EXISTS support_requests (
    id TEXT PRIMARY KEY,
    encrypted_payload TEXT NOT NULL,
    device_hmac TEXT NOT NULL,
    category TEXT NOT NULL,
    platform TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_support_device_time ON support_requests(device_hmac, created_at DESC);

CREATE TABLE IF NOT EXISTS rate_limits (
    rate_key TEXT PRIMARY KEY,
    window_start INTEGER NOT NULL,
    hit_count INTEGER NOT NULL
);
