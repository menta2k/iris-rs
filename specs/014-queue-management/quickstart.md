# Quickstart: Queue management

1. Tests as in 012.
2. Three nodes with kumod. Send mail to an unreachable server through each. **Monitoring → Queues** on any node lists all with their nodes.
3. Suspend until resumed, restart kumod: still suspended. Resume.
4. Make the server reachable, **Retry now**: delivered at once; the timeline shows the delivery.
5. Bounce a queue, send again after 5 seconds: the new mail is not bounced.
