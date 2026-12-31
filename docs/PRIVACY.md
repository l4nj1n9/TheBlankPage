# Privacy policy and legal basis

The Blank Page is a literary live-writing performance platform. This document explains what personal data is processed, why, on what legal basis, and for how long. It also explains why the anonymous audience-measurement identifier is exempt from a cookie-consent banner, while notification subscriptions rely on explicit opt-in consent.

## Summary

- Public spectators can watch live performances, read published final texts, and watch replays **without creating an account**.
- The site runs **no advertising trackers, no third-party analytics scripts, no cross-site trackers, and no behavioural profiling**.
- Audience statistics (unique live spectators, readers of the final text, replay viewers, peak concurrent spectators) are measured **only with a random, purpose-limited first-party identifier**, stored on the server **only as a cryptographic hash that is different for every performance**.
- Notification subscriptions (browser push and email mailing list) are **strictly optional and opt-in**.

## Anonymous audience measurement (`tbp_visitor`)

### What is stored on your device

- Cookie name: `tbp_visitor`.
- Value: a cryptographically random 256-bit hexadecimal token with **no encoded identity, no account link, and no tracking history**.
- Attributes: `HttpOnly` (inaccessible to page JavaScript), `SameSite=Lax`, `Path=/`, `Secure` when served over HTTPS, `Max-Age` of 12 months (365 days).

### What is stored on the server

- The server **never writes the raw token to the database**. It stores only `SHA-256("tbp-visitor-v1" + performance_id + token)` (domain-separated SHA-256 hex digest).
- Because `performance_id` is part of the hash input, the **same visitor produces a different hash for each performance**: visit records cannot be linked across performances in the database.
- Each record (`spectator_visits`) stores only: `performance_id`, `visitor_token_hash`, `first_seen_at`, `last_seen_at`, and `visit_kind` (`live`, `replay`, or `final_text`). **No IP address, user-agent string, or browsing path is stored in visit records.**
- Non-personal integer totals (peak concurrent live spectators, unique live spectators, readers, replay viewers) are kept in `performance_metrics_totals` so aggregate statistics survive retention cleanup.

### Legal basis and cookie-consent treatment

- **Legal basis for processing:** legitimate interest of the publisher in measuring audience attendance of live literary performances and readership of published texts (GDPR Article 6(1)(f)), balanced against data-subject rights by strict minimisation: random identifier, per-performance domain-separated hashing, no IP storage, no cross-performance linkage, no cross-site sharing, and bounded retention.
- **Cookie-banner exemption:** in jurisdictions applying the ePrivacy "audience measurement" exemption (including CNIL guidance in France), strictly necessary first-party cookies used solely to produce anonymous/aggregated audience statistics for the publisher — without cross-site tracking, profiling, or sharing with third parties — are exempt from prior consent when information is provided and an objection mechanism is available. `tbp_visitor` is designed to meet those conditions:
  - strictly limited to audience measurement on this single site;
  - identifier is random and hashed with per-performance domain separation on the server;
  - no cross-referencing with the author account, mailing list, or payment/social networks;
  - no third-party recipient (cookies and statistics stay on this server);
  - lifetime of 12 months, with server-side hashed visit rows deleted after 12 months of inactivity.
- If you prefer not to be counted in unique-visitor statistics, you can delete or block cookies named `tbp_visitor` in your browser settings, or use a private-browsing window; live viewing and replay remain fully functional without this cookie. Because live WebSocket counters also reflect currently connected viewers, instantaneous concurrent-spectator numbers count active connections while unique counts deduplicate only when the identifier is present.

## Retention of performance and visitor data

- **Cookie `tbp_visitor`:** expires after 12 months unless renewed; renewed on subsequent public visits.
- **Hashed `spectator_visits` rows:** purged once `last_seen_at` is older than 12 months (hourly server maintenance job, and at startup).
- **Aggregate totals and `performance_samples`:** kept with the performance as non-personal historical statistics, and permanently deleted when the performance is purged from trash (or via empty-trash, work purge, or text purge).
- **Author session cookies (`tbp_author`) and CSRF cookie (`tbp_csrf`):** authentication security only; session expiry is at most 7 days (with token rotation after 24 hours), CSRF cookie 7 days; both `HttpOnly` and `SameSite=Lax` (`Secure` in HTTPS deployments). These are strictly necessary for the requested service and require no consent.

## Notification subscriptions (push and email)

### Email subscriptions

- **Legal basis:** your explicit **consent** (GDPR Article 6(1)(a)), collected via an unchecked subscription form and confirmed by double opt-in (a confirmation link valid for 72 hours sent by email).
- **Purpose:** notifying you about upcoming or live performances of this site. No newsletters from third parties, no marketing resale.
- **Withdrawal:** every notification email contains an unsubscribe link (token stored hashed on the server). Unsubscribing deletes or deactivates the subscription immediately, without affecting your access to public performances.

### Browser push notifications

- **Legal basis:** your explicit **consent** through both the site's opt-in button and your browser's native notification permission prompt.
- **Data processed:** the browser-generated push subscription endpoint and encryption keys (`p256dh`, `auth`), plus the VAPID public key. These are stored only to deliver push notifications you requested.
- **Withdrawal:** disable notifications in your browser settings or on the site; expired/unsubscribed push endpoints are removed when push delivery fails permanently.

## Security measures

- Passwords are hashed with Argon2id; only password hashes are stored.
- Sessions use `HttpOnly`, `SameSite=Lax` cookies (with `Secure` under HTTPS) and periodic rotation with a short grace window.
- State-changing forms and JSON requests are protected by CSRF tokens, Origin checks, and WebSocket Origin verification.
- Login, password reset, subscription, and other abuse-prone endpoints are rate-limited. Rate-limit records store hashed/bucketed client keys and are pruned hourly.
- User-authored Markdown is escaped and rendered with a fixed tag whitelist (no raw HTML, scripts, or event handlers from author text).
