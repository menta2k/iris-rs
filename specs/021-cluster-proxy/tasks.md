# Tasks: Routes between nodes through kumo-proxy

- [X] T001 Types and trait in crates/iris-core/src/proxy_route.rs
- [X] T002 Migration 0035 and repository, with tests in crates/iris-db/tests/proxy_routes.rs

## US1 See whether every node can send from every address

- [X] T003 [US1] Tests, then crates/iris-policy/src/proxy_routes.rs; compare with the rendered policy
- [X] T004 [US1] Tests with fake proxies, then the probe in crates/iris-selftest/src/proxy.rs
- [X] T005 [US1] Job in crates/iris-workers/src/proxy_routes.rs, with tests; start it in bin/iris/src/workers.rs
- [X] T006 [US1] Contract tests, then `GET /cluster/proxy-routes` and the Self Test group
- [X] T007 [US1] Self Test and Cluster Health pages, with tests

## US2 Set up the proxy with one command

- [X] T008 [US2] Tests, then bin/iris/src/proxy/ (install, status, uninstall)
- [X] T009 [US2] Run it against the real package with systemd in a container

## US3 Hear about it

- [X] T010 [US3] Alert kind `proxy_route_failing`, with tests
- [X] T011 [US3] `route_problems` in the preview, and the question before Apply

## Polish

- [X] T012 Probe against a real kumo-proxy: works, address missing, off; no errors in its log
- [X] T013 Docs: cluster-egress-kumo-proxy.md, deploy-bare-metal-cluster.md, clustering.md, alerting, release notes, roadmap
- [X] T014 Full checks, code and security review
- [X] T015 Added on request, without a spec of its own: import a DKIM private key (crates/iris-secrets/src/dkim.rs, DKIM Domains, Domain Health)

## Results

Two nodes with systemd, Iris as a cluster, and the kumo-proxy 2026.12.14 of the package:

- `iris proxy install` set up, started and registered the proxy on both; a second run had nothing to do. It named the one address that its host did not have.
- Both nodes reported their routes; a stopped proxy, a missing address and a missing endpoint were each named. The service came back after its process was killed.
- It refused a foreign service file, a port in use, `0.0.0.0`, and to run without root.
- Found there: kumo-proxy keeps an id in `/opt/kumomta/etc` and does not start if it cannot write it. The service has a folder of its own for it.

## Review

- **Root through the environment file**: the command took every variable from `iris.env`, which the user `iris` can replace, and looked up `systemctl` in `PATH`. It takes only `IRIS_*` now and uses the full path.
- Alerts, Self Test and Cluster Health judged VMTAs that were not applied yet. They use the applied configuration now; the preview uses the pending one, and nodes check both.
- A disabled VMTA with the same address changes the route in the policy; the check follows it.
- An interrupted install is repaired by the next run.
- A proxy that a VMTA names was called that of the owner node.
