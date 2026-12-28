# Research: Signed return addresses

- **How the policy gets the secret**: from a file next to the DKIM keys. That folder is already writable for Iris and readable for KumoMTA on every node. Alternative: the environment, as for SMTP passwords; rejected, the loader that `iris kumomta install` wrote passes only known names, so it would have to run again on every node.
- **When the secret is made**: by the first node that needs it, with `INSERT … ON CONFLICT DO NOTHING`, so that all get the same one. The API does not touch it.
- **Policy format**: 2, but only for configurations that name the file. An earlier version ignores the unknown field and would sign with an empty secret. All others stay at 1, so mixed versions keep working.
- **Separate from the YAML secret**: the operator's secret is per node and unknown to the others. Both are recognised, so changing over loses nothing.
- **Without a DKIM key**: no return address. A fixed fallback would not match the From domain and could break SPF alignment.
- **Listing DNS records**: from the VMTAs: EHLO names for MX, public addresses for SPF. Behind NAT they can differ, so a mismatch in the self-test is a warning.
