# Phase 0 Research: Tools → Self Test

Decisions that resolve the Technical Context. No open `NEEDS CLARIFICATION` remained after the
spec's Assumptions section; the items below record the chosen approach and rejected alternatives.

## 1. DNS checks (A/AAAA, PTR + FCrDNS, MX, TXT for SPF/DKIM)

- **Decision**: Reuse `hickory-resolver` 0.24 (`TokioAsyncResolver`), already used by
  `crates/iris-api/src/handlers/domain_check.rs`. Use `ipv4_lookup`/`ipv6_lookup` (or `lookup_ip`)
  for EHLO A/AAAA, `reverse_lookup` for the egress IP's PTR, `mx_lookup` for MX, and `txt_lookup`
  for SPF (`v=spf1`) and DKIM (`selector._domainkey`).
- **FCrDNS**: after `reverse_lookup` yields PTR name(s), forward-resolve each PTR name and confirm
  the original egress IP is in the result — the standard forward-confirmed reverse-DNS check.
  Distinguish three states: no PTR, PTR present but not forward-confirmed (warn), confirmed (pass).
- **Rationale**: Already a workspace dependency and proven in domain_check; the engine wraps these
  behind a `DnsProbe` trait so the pure check logic is tested with a fake resolver (no network).
- **Alternatives rejected**: shelling out to `dig`/`host` (non-deterministic, platform-dependent,
  harder to test); adding `trust-dns`/other resolver (duplicate dependency).

## 2. DKIM key matching (not just "a record exists")

- **Decision**: Parse the published `selector._domainkey` TXT into its `v=DKIM1; k=…; p=<base64>`
  tags, extract the `p=` public key, and compare it to iris's configured public key for that
  `DkimDomain` (`DkimDomain.public_key`). Normalize both (strip PEM armor/whitespace, compare the
  DER/base64 body) before equality. Report: no record / present-but-mismatch / match.
- **Rationale**: FR-007 requires confirming the *published* key matches the *configured* key, which
  catches the common "rotated selector / stale DNS" failure the existing domain_check misses.
- **Alternatives rejected**: only checking `v=dkim1` presence (what domain_check does today — kept
  as the weakest signal but insufficient alone).

## 3. SPF presence + multi-record + plausible authorization

- **Decision**: Look up the domain TXT set; count `v=spf1` records (≥2 is an RFC-invalid failure).
  Presence/absence is the primary pass/fail. "Plausible authorization of egress IPs" (SHOULD,
  FR-008) is a best-effort secondary signal: a shallow scan of the SPF record's `ip4:`/`ip6:`
  mechanisms for the configured egress IPs (no recursive `include:`/`a`/`mx` expansion in v1).
- **Rationale**: Full SPF evaluation (recursive includes, 10-lookup limit) is a large sub-project;
  shallow presence + direct-ip scan delivers the operator value now and is clearly bounded.
- **Alternatives rejected**: full RFC 7208 SPF evaluator (scope creep, out of v1).

## 4. TLS certificate validation (chain, expiry, hostname)

- **Decision**: Use `tokio-rustls` 0.26 with the `webpki-roots` 0.26 trust anchors to open a TLS
  connection to each TLS endpoint and validate the chain; parse the leaf certificate (via rustls's
  cert + an x509 parser already transitively available, else `x509-parser`) for `notAfter` (expiry;
  warn if within 30 days, fail if expired) and subject/SAN (hostname match). For a listener with a
  local `tls_cert_path`, validate the on-disk certificate file's chain/expiry/hostname without
  requiring a live handshake; for egress TLS-required domains, probe the destination's STARTTLS/TLS.
- **Rationale**: tokio-rustls + webpki-roots are already workspace deps (`Cargo.toml`); no new
  crate needed except possibly `x509-parser` for `notAfter`/SAN extraction.
- **TLS endpoints derived from config**: listeners with `tls_enabled == true` (cert at
  `tls_cert_path`); `TlsPolicy` rows with `mode == "require"` (probe that destination domain).
- **Alternatives rejected**: `native-tls`/OpenSSL (the workspace is rustls-only, per
  `reqwest`/`sqlx` features); shelling to `openssl s_client` (non-deterministic, untestable).
- **Open implementation detail (resolved in tasks)**: confirm whether a thin `x509-parser` dep is
  needed for `notAfter`/SAN, or whether rustls's parsed cert exposes enough. Behind `TlsProbe` so
  tests stay offline regardless.

## 5. Concurrency, timeouts, and per-check isolation

- **Decision**: Run checks concurrently with `futures`/`tokio` (e.g. `JoinSet`), each wrapped in
  `tokio::time::timeout` (~5s default). Every check returns a `CheckResult` even on error/timeout
  (mapped to `fail`/`unknown`); no check can abort the aggregate (FR-013, FR-014). Bound total
  concurrency (e.g. a semaphore) so a huge config does not open unbounded sockets.
- **Rationale**: Meets SC-003 (one bad target never blanks the report) and SC-005 (~30s for a few
  dozen targets) by overlapping I/O.
- **Alternatives rejected**: sequential checks (too slow, violates SC-005); unbounded concurrency
  (socket/FD exhaustion on large configs).

## 6. Config enumeration (where targets come from)

- **Decision**: The `iris-api` handler reads the active configuration through existing repositories
  — `list_vmtas()` (EHLO + egress IP), `DkimRepo::list()` (domain + selector + public_key + enabled;
  enabled only), `list_listeners()` (tls_enabled/tls_cert_path/hostname), `TlsRepo::list()` (domain
  + mode) — and maps them into `iris-selftest::CheckTarget` values. The engine never touches the DB.
- **Rationale**: Keeps the engine pure/testable (constitution VI) and reuses the single source of
  truth for configuration.
- **Alternatives rejected**: reading the rendered kumod snapshot (indirection; the repositories are
  the authoritative, already-exposed source).

## 7. RBAC permission

- **Decision**: Add a dedicated `Permission::ToolsRead` → string `"tools:read"`, granted to the
  same roles that currently receive `DkimRead` (admin + operator) in `crates/iris-core/src/permission.rs`.
- **Rationale**: A dedicated permission lets operators scope access to diagnostic tools distinctly
  and keeps the Tools menu's future tools under one gate (FR-002, FR-019). The change is small and
  contained (enum + string map both directions + role-grant arrays).
- **Alternatives rejected**: reusing `DkimRead` (conflates deliverability config read with the
  broader system diagnostic, and the tool also reads VMTAs/listeners); `All`-only (too coarse).

## 8. Frontend

- **Decision**: New `frontend/src/pages/tools/SelfTest.vue` using the existing `apiFetch` from
  `services/http`, `PageHeader` component, and the reactive/busy/error pattern from
  `DomainCheck.vue`. New route `/tools/self-test`; new `Tools` NavSidebar section with a `Self Test`
  item gated on `tools:read`, structured to hold future items.
- **Rationale**: Consistency with existing pages; direct reuse of the established HTTP + layout
  patterns.
- **Alternatives rejected**: a bespoke client/layout (inconsistent, more code).

## 9. Result model & "nothing to check"

- **Decision**: A category with zero configured targets renders as an explicit "nothing to check"
  state (FR-017), not an error and not a silent omission; it does not drag the aggregate to warn/fail.
- **Rationale**: Empty-config and partial-config are first-class (edge cases in the spec).
