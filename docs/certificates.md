# TLS certificates

Iris obtains certificates for your mail hosts from an ACME authority such as Let's
Encrypt, puts them on every node and renews them. It proves control of the domain
with a DNS record, so no web server is needed. The DNS provider must be Cloudflare.

## Set up

1. **Certificate directory.** `integrations.certificate_dir`
   (`/opt/kumomta/etc/tls` by default) must be writable for Iris and readable for
   KumoMTA under the same path, on every node. Keys are readable only for the account
   Iris runs as, so run KumoMTA under the same one. In containers, use a shared volume.
2. **Cloudflare token.** In Cloudflare, create a *custom token* with the permissions
   *Zone / Zone / Read* and *Zone / DNS / Edit*, limited to the zones of your mail
   hosts. Do not use the global API key.
3. **Operations → TLS Certificates.** Enter an email address, choose *Let's Encrypt
   staging*, and add the token. **Test** lists the zones that it reaches.
4. **Request a certificate** for a mail host, such as `mx1.example.com`. It takes a
   minute or two. The page shows the reason if it fails.
5. Once this works, choose *Let's Encrypt* as the authority and press **Renew**.
   Staging certificates are not trusted by anyone.
6. **Listeners**: enable TLS and enter the two paths shown on the page, then use
   **Apply config**. This is needed once; renewals keep the paths.

## Afterwards

- Certificates are renewed 30 days before they expire, or at half of their life if they
  are valid for less than 60 days. If that fails, the current one
  stays in use, the page shows the reason, and Iris tries again after 1, 6 and then
  every 24 hours. Let's Encrypt limits failed attempts, so fix the cause before
  pressing **Try now** repeatedly.
- Nodes fetch a new certificate within a minute. KumoMTA reads the files again within
  5 minutes, without a restart. A node that was offline catches up when it returns.
- **Delete** stops renewal. The files stay on the nodes, because a listener may still
  use them; remove them by hand.

## Security

The private keys, the ACME account key and the Cloudflare token are encrypted in the
database with `IRIS_CIPHER_KEY`, and never returned, logged or put into the policy.
Files are written with mode `0600`.

## If it does not work

| Reason shown | What to do |
|--------------|------------|
| the API token cannot see a zone | The token does not include the zone; change it in Cloudflare |
| the DNS record was not visible | Check that the domain's name servers are Cloudflare's. Behind a firewall, set `integrations.acme_dns_servers` to resolvers Iris can reach |
| the authority does not answer | Iris needs outgoing HTTPS to it. For a private one, set `integrations.ca_file` |
| "write …: Permission denied" in Workers | See step 1 |
