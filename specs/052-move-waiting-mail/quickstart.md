# Quickstart: trying a move

1. Two groups `cold` and `warm`, a rule that sends a test domain through `cold`, a receiver that defers `cold`.
2. Send three messages; they wait in `cold@<domain>`.
3. Queues → the queue → "Move waiting mail" → `warm` → confirm. Expect: delivered through `warm`, the move listed as done with 3 found, 0 left, 3 arrived.
4. Mail Logs shows "Requeued by an administrator" for each; the investigation page shows the group `warm`.
5. Give a VMTA of `warm` an address with a mask directly in the database; the move is refused and the three messages stay in their queue.
