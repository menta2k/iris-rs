# Research: Node maintenance

- **D1 Refuse at MAIL FROM.** A handler for `smtp_server_mail_from` that rejects with `421 4.3.2`. It is outside the init block, so kumod does not restart. Rejected: disabling listeners (needs a restart, and a refused connection gives no reason).
- **D2 In the registry, not the snapshot.** Maintenance concerns one node and must work while unapplied changes exist. The reconciler already renders again when a peer's proxy address changes; maintenance is handled the same way.
- **D3 Handlers and reload.** The handler takes effect when kumod sees the changed file, in its own configuration directory within about 10 seconds, or by the reload hook. Whether kumod 2026.12.14 really uses the new handler after that is checked in the live test.
- **D4 Empty.** From the node's queue numbers of 014. "Empty" needs numbers not older than 60 seconds.
- **D5 Gate at the node.** The published configuration stays one row. A node that sees an unfinished deployment for exactly this revision adopts only when it is its turn. A node with the previous Iris version ignores the gate; the page warns if one is present.
- **D6 Health.** kumod answers its metrics address throughout the waiting time, checked by the node itself and written to the deployment.
- **D7 Going back.** Restore the previous version (011) and apply it at once to the nodes that already changed. Nothing new is invented.
