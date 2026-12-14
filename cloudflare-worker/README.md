# Local Flow Encrypted Reviews & Support Worker

Zero user data is ever written to GitHub. Public reviews, encrypted emails (AES-256-GCM + HMAC-SHA256 duplicate hashes), compressed screenshots, and encrypted support tickets live exclusively inside your private Cloudflare D1 database, and support emails route straight to your private inbox.

## 1-Minute Setup

```bash
cd cloudflare-worker
npx wrangler login
npx wrangler d1 create local-flow-db
# Copy the returned database_id into wrangler.toml

npx wrangler d1 execute local-flow-db --remote --file=schema.sql

# Set required private secrets (never committed to Git):
npx wrangler secret put HMAC_SECRET
npx wrangler secret put DATA_ENCRYPTION_KEY
npx wrangler secret put SUPPORT_TO_EMAIL
npx wrangler secret put RESEND_API_KEY   # or WEB3FORMS_ACCESS_KEY

npx wrangler deploy
```

Then set `window.LOCAL_FLOW_API_BASE = 'https://local-flow-api.<your-subdomain>.workers.dev'` in `docs/app.js` (or `docs/index.html`)!
