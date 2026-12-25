# Phase 1 Data Model: Tools → Self Test

All types are **transient** (computed per run, not persisted). They live in the `iris-selftest`
crate and serialize into the API `{data: …}` envelope. Field constraints below are the canonical
source for the implementing tasks.

## Enums

### CheckStatus
One of: `pass` | `warn` | `fail` | `unknown`.
- `pass`: the check succeeded.
- `warn`: succeeded but with a caveat (e.g. certificate within the near-expiry window; PTR present
  but not forward-confirmed; SPF present but egress IP not directly authorized).
- `fail`: the check definitively failed (missing record, expired/untrusted cert, key mismatch).
- `unknown`: the check could not be completed (timeout, resolver/network error, host unreachable).

### CheckCategory
One of: `dns` | `dkim` | `spf` | `tls`.

### AggregateVerdict
One of: `healthy` | `warnings` | `failures`.
- Rollup rule: `failures` if any `CheckResult.status == fail`; else `warnings` if any `warn` or
  `unknown`; else `healthy`. An all-empty run (no targets) is `healthy`.

## Entities

### CheckTarget (engine input; built by the API handler from config)
A configured item to be checked. One of these shapes (tagged):
- **Vmta**: `ehlo_hostname: String` (non-empty), `egress_ip: String` (non-empty, parseable as IPv4
  or IPv6). Source: `Vmta.ehlo_domain`, `Vmta.ip_address`.
- **DkimDomain**: `domain: String` (non-empty), `selector: String` (non-empty, default `default`),
  `configured_public_key: String` (non-empty; iris's stored key). Source: enabled `DkimDomain`
  (`domain`, `selector`, `public_key`); disabled domains are NOT targets.
- **SendingDomain**: `domain: String` (non-empty), `egress_ips: Vec<String>` (for the SHOULD SPF
  authorization scan; may be empty). Source: domains derived from DKIM domains + VMTA EHLO domains.
- **TlsEndpoint**: `kind: TlsEndpointKind` (`listener_cert` | `egress_require`), `hostname: String`
  (non-empty), plus either `cert_path: String` (listener) or `target_domain: String` (egress).
  Source: `Listener` with `tls_enabled == true` (`hostname`, `tls_cert_path`); `TlsPolicy` with
  `mode == "require"` (`domain`).

Constraints: targets with an empty required field are skipped and surfaced as an `unknown`
configuration-level result (never a panic). `egress_ip` that does not parse → `unknown` with a hint.

### CheckResult (one diagnostic outcome)
- `category: CheckCategory` — which group it belongs to.
- `target_label: String` (non-empty) — human label for the item (e.g. the VMTA EHLO host, the DKIM
  `selector._domainkey.domain`, the TLS endpoint hostname).
- `check_name: String` (non-empty) — the specific sub-check, e.g. `ehlo_a`, `egress_ptr`,
  `ptr_fcrdns`, `mx`, `dkim_txt`, `dkim_key_match`, `spf_present`, `spf_multi`, `spf_authorizes_ip`,
  `tls_chain`, `tls_expiry`, `tls_hostname`.
- `status: CheckStatus`.
- `observed: Option<String>` — the observed value(s) (resolved IPs, PTR name, MX hosts, cert
  `notAfter`/issuer/SAN, the published-vs-expected key state). MUST NOT contain any private key
  material or secret (constitution VIII).
- `hint: Option<String>` — required (`Some`) whenever `status != pass`; a short remediation hint.
  `None` only when `status == pass`.

Invariant: `status != pass` ⇒ `hint.is_some()`.

### CheckGroup (presentation grouping; MAY be computed server- or client-side)
- `category: CheckCategory`.
- `results: Vec<CheckResult>` — may be empty.
- `empty_reason: Option<String>` — `Some("nothing to check")` when the category has no configured
  targets (FR-017); `None` otherwise.

### SelfTestReport (top-level result returned to the client)
- `verdict: AggregateVerdict` — rolled up per the rule above.
- `generated_at: DateTime<Utc>` (RFC 3339) — when the run completed (FR-016).
- `duration_ms: u64` — wall-clock time the run took.
- `counts: { pass: u32, warn: u32, fail: u32, unknown: u32 }` — tallies across all results.
- `groups: Vec<CheckGroup>` — the per-category results (dns, dkim, spf, tls), each possibly empty.

### SelfTestOptions (engine knobs; defaults, not operator-configurable in v1)
- `per_check_timeout: Duration` — default ~5s (FR-014).
- `near_expiry: Duration` — default 30 days (TLS warn threshold).
- `max_concurrency: usize` — default bound (e.g. 16) on in-flight checks.

## Probe traits (I/O boundary — enables offline tests)

### DnsProbe (async)
- `lookup_ip(host) -> Vec<IpAddr>` (A/AAAA)
- `reverse(ip) -> Vec<String>` (PTR names)
- `mx(domain) -> Vec<String>` (exchange hosts)
- `txt(name) -> Vec<String>` (raw TXT strings; used for SPF + DKIM)
Errors map to `unknown`; empty results map to `fail`/`warn` per the check.

### TlsProbe (async)
- `inspect_endpoint(hostname, target) -> TlsInspection` where `TlsInspection` carries
  `chain_trusted: bool`, `not_after: Option<DateTime<Utc>>`, `hostname_matches: Option<bool>`,
  `issuer: Option<String>`, `error: Option<String>`.
- `inspect_cert_file(path, hostname) -> TlsInspection` for listener on-disk certs.
Never returns raw private key bytes.

## Mapping from existing config (authoritative sources)

| Target field | Source (crates/iris-core/src/entity.rs) |
|---|---|
| Vmta.ehlo_hostname / egress_ip | `Vmta.ehlo_domain` / `Vmta.ip_address` |
| DkimDomain.domain/selector/configured_public_key | `DkimDomain.domain`/`.selector`/`.public_key` (enabled only) |
| TlsEndpoint(listener) hostname/cert_path | `Listener.hostname` / `Listener.tls_cert_path` where `tls_enabled` |
| TlsEndpoint(egress) target_domain | `TlsPolicy.domain` where `mode == "require"` |
| SendingDomain.domain | union of DKIM domains + VMTA EHLO domains |
