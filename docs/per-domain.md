# Per-Domain Deliverability

iris-rs tracks deliverability posture per recipient/sending domain.

- **DKIM Domains** — generate + store (encrypted) signing keys; the renderer
  emits `msg:dkim_sign(...)` per signer.
- **TLS Policy** — `require` / `relax` / `disable` per receiving domain for
  broken-cert receivers; rendered into the egress TLS decision.
- **Suppressions** — Redis-backed list with TTL + per-mailclass entries; hard
  bounces auto-suppress (subject to global settings).
- **Domain Bounce Readiness** (`POST /api/v1/domain-check`) — live MX / SPF /
  DKIM lookups via the resolver; reports readiness per check.
- **Feedback Loops** — per-domain FBL endpoints with optional verification;
  ARF reports are ingested and classified.
- **DMARC** — aggregate XML reports are decompressed, parsed, and surfaced with
  per-domain stats.
