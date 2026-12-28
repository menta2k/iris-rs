# Per-Domain Deliverability

iris-rs tracks deliverability posture per recipient/sending domain.

- **DKIM Domains** — generate or import signing keys, stored encrypted; the renderer
  emits `msg:dkim_sign(...)` per signer. See [Importing a DKIM key](#importing-a-dkim-key).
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

## Domain health

**Deliverability → Domain Health** asks the DNS about every enabled DKIM domain at least
every 6 hours, or when you press **Check now**:

| Check | Failing | Warning |
|---|---|---|
| DKIM | the record is missing or has another key | |
| SPF | no record, several, or one that receivers reject | an egress IP is not allowed |
| DMARC | several records, or no valid policy | no record |
| MX | | no record |

If the DNS does not answer, the check is *unknown*, the last known result stays visible, and
nothing is recorded as a change. Private egress IPs are left out of the SPF check, because
receivers see another address. Changes are kept for 400 days.

API: `GET /api/v1/domains/health`, `GET /api/v1/domains/{domain}/health/changes`
(`dkim:read`), `POST /api/v1/domains/{domain}/check` (`dkim:write`).

## Importing a DKIM key

To keep signing with a key that is published already, for example when moving from
OpenDKIM or another mail server, paste the private key when adding the domain, and use the
same selector. The TXT record then stays as it is; Domain Health confirms that both match.
For a domain that has a key in Iris already, choose *Import a private key* where a new key
is made; the steps below stay the same.

The key must be RSA with 1024 to 4096 bits, in PEM form (`BEGIN PRIVATE KEY` or
`BEGIN RSA PRIVATE KEY`) and without a passphrase. It is stored encrypted and never shown
again. Ed25519 keys cannot be used.

API: the optional `private_key` of `POST /api/v1/dkim-domains` and
`POST /api/v1/dkim-domains/{id}/rotation`.

## Replacing a DKIM key

1. **Make a new key** (Domain Health → *Key and history*). Mail is still signed with the old one.
2. Publish the TXT record shown, and leave the old one in place.
3. **Check the record and use the new key.** Iris refuses as long as the DNS does not show
   exactly the new key.
4. **Apply the configuration.** From then on mail is signed with the new key.
5. After 7 days Iris deletes the old private key from the database and from every node. The
   page then says which record you can remove from the DNS. As long as the switch is not
   applied, or a node still uses the old configuration, the old key stays.

Restoring an earlier configuration version keeps the current key.

If a key may have been stolen, choose *Delete the old key now* after the apply, and remove
its record from the DNS at once: as long as it is published, mail signed with the stolen key
is accepted.

API: `POST` and `DELETE /api/v1/dkim-domains/{id}/rotation`, `POST .../rotation/switch`.

## Suppressions and bounce rules

- **Look up** a whole address to see whether mail to it is refused, and the bounce that
  caused it (needs `mail:read` as well).
- **Import** takes CSV files up to 20 MB with the columns `address`, `mailclass`, `reason`
  and `expires_at`; only the address is required. Bad lines are reported and skipped.
- **Bounce rules** decide what a refusal means. The first that matches counts; without a
  match Iris decides. KumoMTA remembers for up to a minute that an address was allowed. Try an answer on the page before you rely on a rule.
