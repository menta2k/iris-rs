# Parity Audit (SC-002)

Confirms every user-facing feature of the original Go `iris`
(https://github.com/menta2k/iris) maps to an iris-rs endpoint + page, or is a
recorded, approved omission. Grouped as the UI nav.

Legend: ✅ implemented · 🟡 implemented in stub mode (live integration deferred,
behind the same API) · ⬜ approved omission.

## Dashboard
| Feature | Endpoint | Page | Status |
|---------|----------|------|--------|
| Summary tiles | `GET /dashboard/summary` | Dashboard | ✅ |
| Prometheus time-series / histograms / mailclass + domain stats | `GET /dashboard/summary` (counts) | Dashboard | 🟡 (Prometheus client deferred; counts over TimescaleDB) |

## Sending (Outbound)
| Feature | Endpoint | Page | Status |
|---------|----------|------|--------|
| Listeners | `/listeners` | Listeners | ✅ |
| VMTAs | `/vmtas` | VMTAs | ✅ |
| VMTA Groups | `/vmta-groups` | VMTA Groups | ✅ |
| Routing Rules | `/routing-rules` | Routing Rules | ✅ |
| IP Warmup schedules | `/warmup-schedules` | IP Warmup | ✅ (warmup worker 🟡) |
| Delivery Blueprints | `/blueprints` | Delivery Blueprints | ✅ |
| Shaping Automation (TSA) | `/automation-rules` | Shaping Automation | ✅ |

## Monitoring / Operations
| Feature | Endpoint | Page | Status |
|---------|----------|------|--------|
| Mail Logs (live) | `/mail-records` + `/events/stream` (SSE) | Mail Logs | ✅ |
| Bounces + Bounce Actions | `/bounces`, `/dsn-messages` | Bounces, Bounce Actions | ✅ |
| Feedback (ARF) | `/feedback-reports` | Feedback | ✅ |
| DMARC Reports | `/dmarc/reports` | DMARC Reports | ✅ |
| ESP / Inbox Monitoring | `/monitoring/accounts`, `/monitoring/probes*` | Inbox Accounts, Inbox Probes | ✅ (IMAP/POP3 fetch 🟡 stub default) |
| LLM header spam analysis | `iris-llm` (optional) | — | 🟡 (graceful absence; no key → disabled) |
| Queues (suspend/resume/bounce) | `/queues`, `/queues/action` | Operations Console | ✅ (MTA exec 🟡 stub) |
| Worker Errors log | `/worker-errors` | Worker Errors | ✅ |

## Configuration
| Feature | Endpoint | Page | Status |
|---------|----------|------|--------|
| KumoMTA Config (preview/apply/status/applied) | `/kumo-config/*` | KumoMTA Config | ✅ |
| Global Settings | `/global-settings` | Operations Console | ✅ |
| Subject Classifications | `/subject-classifications` | Subject Classifications | ✅ |
| Feedback Loops (+verify) | `/feedback-loops` | Feedback Loops | ✅ |
| Event Processors (+test: redis/webhook/greenarrow) | `/event-processors*` | Event Processors | ✅ (live dispatch 🟡) |
| System Monitor (+test notification) | `/system-monitor*` | Operations Console | ✅ (SMTP send 🟡 stub) |
| Retention (compression/drop + run) | `/retention*` | Retention | ✅ |

## Deliverability
| Feature | Endpoint | Page | Status |
|---------|----------|------|--------|
| DKIM Domains (+key gen) | `/dkim-domains` | DKIM Domains | ✅ |
| TLS Certificates (ACME account/issue/renew/delete, DNS-01/HTTP-01) | `/acme/certificates*` | TLS Certificates | 🟡 (stub self-signed; live ACME deferred behind same API) |
| TLS Policy (require/relax/disable) | `/tls-policies` | TLS Policy | ✅ |
| Suppressions (Redis + TTL + mailclass + DSN) | `/suppressions`, `/dsn-messages` | Suppressions | ✅ |
| Domain Bounce Readiness (MX/SPF/DKIM) | `/domain-check` | Domain Readiness | ✅ |

## Inbound
| Feature | Endpoint | Page | Status |
|---------|----------|------|--------|
| Inbound Routes (maildir/forward/webhook + rspamd per route) | `/inbound-routes` | Inbound Routes | ✅ |
| Rspamd Results | `/rspamd-results` | Rspamd Results | ✅ (rspamd scan 🟡 stub) |

## Tools
| Feature | Endpoint | Page | Status |
|---------|----------|------|--------|
| Diagnose (sender diagnostics) | `/tools/diagnose` | Operations Console | ✅ |
| RBL/DNSBL Check | `/tools/rbl-check` | Operations Console | 🟡 (format check; live DNSBL lookups deferred) |

## Access / Security
| Feature | Endpoint | Page | Status |
|---------|----------|------|--------|
| Users (CRUD, enable/disable, roles) | `/users*` | Users | ✅ |
| MFA & Permissions (TOTP enroll/confirm/disable) | `/auth/mfa/*` | MFA & Permissions | ✅ |
| Injection API credentials (GreenArrow, set password) | `/injection-credentials*`, `/inject` | Injection API | ✅ |
| Audit Log | `/audit` | Audit Log | ✅ |

## Auth
| Feature | Endpoint | Status |
|---------|----------|--------|
| Password login | `/auth/login` | ✅ |
| TOTP MFA verify | `/auth/mfa/verify` | ✅ |
| Current user | `/auth/me` | ✅ |
| Change password | `/auth/change-password` | ✅ |
| Logout | `/auth/logout` | ✅ |
| Signed stateless sessions | (HMAC tokens) | ✅ |
| Bootstrap first owner from env | (startup) | ✅ |

## Approved omissions / deviations
- **Native gRPC gateway** — intentionally replaced by a clean REST/JSON API
  (decision locked in the spec; routes redesigned, not byte-compatible).
- **Prometheus-backed dashboard panels** — API shape present; the live
  Prometheus client is deferred. Dashboard currently serves TimescaleDB counts.
- **Live IMAP/POP3, ACME, rspamd, SMTP, DNSBL** — all run in stub mode by
  default (constitution: runs with no live MTA). The traits + endpoints are in
  place; swapping the stub for the live client is a drop-in behind the same API.

## Cross-cutting (verified)
- RBAC enforced server-side on every gated handler.
- Secrets AES-GCM encrypted at rest; never logged or returned (see the
  secret-leak audit test, T118).
- Deterministic, lint-gated policy generation (golden test, T119).
- Supervised, restart-on-panic workers.
EOF
echo "parity-audit.md written"