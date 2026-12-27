# Quickstart: Node maintenance

1. Tests as in 012.
2. Three nodes with kumod. Queue mail on node 2, start its maintenance: SMTP to node 2 gives `421`, `/health/traffic` 503, waiting mail is delivered, then "empty".
3. End maintenance: mail is accepted, kumod kept its process.
4. Apply node by node: nodes change one after another.
5. Stop kumod of node 2 and apply node by node: it stops at node 2; node 3 keeps the old policy. Start kumod, "Try again": it finishes.
