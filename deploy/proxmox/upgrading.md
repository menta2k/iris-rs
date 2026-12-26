# Upgrading iris (single node and cluster)

How to move an existing iris deployment — one built by [`iris-vm.sh`](./iris-vm.sh)
— to a newer release. Upgrading replaces the `iris` binary from a new `.deb`,
applies any new database migrations, and restarts the service. Your config,
secrets, data disk, Postgres and Valkey are left in place.

## What an upgrade touches

- **Binary**: `/usr/bin/iris` is replaced by the new `.deb`.
- **Config**: `/etc/iris/iris.yaml` is a `conf-file` (`noreplace`) — your edits are
  kept; a new default is written as `iris.yaml.dpkg-dist` for you to diff.
  `/etc/iris/iris.env` (secrets + connections) is created by the installer, not
  the package, so it is never touched.
- **Database**: schema migrations are embedded in the binary and applied on
  startup **only on the datastore node** (node 1 — it alone has
  `migrate_on_start: true`; app nodes connect to the same shared Postgres with
  migrations disabled). So the schema is migrated exactly once, by node 1.
- **Service is stopped, disabled, and not restarted**: upgrading from 0.1.0/0.2.0
  leaves `iris` **stopped and disabled** (the installed package's removal script
  runs on upgrade), and the post-install does not start it. So every step below
  runs `systemctl enable iris` **and** `systemctl restart iris` — `enable` undoes
  the disable, `restart` starts it (or swaps to the new binary if it is already
  running). This is fixed from the release after 0.2.0.
- **Health check can race the restart**: the unit is `Type=simple`, so
  `systemctl restart` returns before iris has bound `:8080`. A `curl` fired
  immediately after will get "connection refused"; retry for a few seconds
  (the loops below do this) rather than assuming it failed.

Migrations are additive (new columns/tables), so an old binary keeps working
against the already-migrated schema during the short rolling window. This is why
node 1 is upgraded first in a cluster.

> **Web UI:** releases from v0.2.0 on embed the web UI into the binary, so after
> upgrading, each node serves the UI **and** API on its own `:8080`. No separate
> frontend service is needed.

## 0. Get the package and back up

On each node you will upgrade, fetch the new `.deb` (replace `VER`, e.g. `0.2.0`):

```bash
VER=0.2.0
curl -fsSLO "https://github.com/menta2k/iris-rs/releases/download/v${VER}/iris_${VER}_amd64.deb"
sha256sum "iris_${VER}_amd64.deb"   # compare against the checksum on the release page
```

**Back up Postgres first** (run on the datastore node — node 1 — which holds the
database on its data disk):

```bash
sudo -u postgres pg_dump iris | gzip > "/var/lib/iris/iris-pre-${VER}.sql.gz"
```

Keep the **old** `.deb` too, so a rollback is a single reinstall. If you no
longer have it, it is on the previous GitHub Release.

## Single node

```bash
VER=0.2.0
cd /root   # wherever the .deb was downloaded
# 1. (done above) back up the database
# 2. install the new package. --force-confold keeps your /etc/iris/iris.yaml
#    non-interactively (without it, apt stops at a conffile prompt that, in a
#    pasted block, swallows the next command).
sudo apt install -y -o Dpkg::Options::=--force-confold "./iris_${VER}_amd64.deb"
# 3. enable + (re)start — migrations apply on startup
sudo systemctl enable iris
sudo systemctl restart iris
# 4. verify (retry: the service binds :8080 a moment after restart returns)
for i in $(seq 15); do curl -fsS http://localhost:8080/health && break; sleep 1; done; echo
journalctl -u iris -n 30 --no-pager | grep -i migrat   # "database migrations applied"
```

Then open `http://<node-ip>:8080/` in a browser — the web UI should load.

## Cluster (3 nodes)

Upgrade **node 1 (datastore) first** so the single schema migration is applied,
then the app nodes **one at a time**. With 3 nodes, taking one down keeps Raft
quorum (2 of 3), so the control plane stays available throughout; Postgres and
Valkey on node 1 are not stopped by an `iris` restart.

Identify the datastore node from the install summary (the node marked
`datastore + app`, normally `iris-1`).

**Step 1 — datastore node (node 1):**

```bash
VER=0.2.0
cd /root
# backup already taken in step 0
sudo apt install -y -o Dpkg::Options::=--force-confold "./iris_${VER}_amd64.deb"
sudo systemctl enable iris
sudo systemctl restart iris
journalctl -u iris -n 30 --no-pager | grep -i migrat   # confirm migrations applied
for i in $(seq 15); do curl -fsS http://localhost:8080/health && break; sleep 1; done; echo
```

**Step 2 — each app node (node 2, then node 3), one at a time:**

```bash
VER=0.2.0
cd /root
sudo apt install -y -o Dpkg::Options::=--force-confold "./iris_${VER}_amd64.deb"
sudo systemctl enable iris
sudo systemctl restart iris
# wait until this node reports healthy before moving to the next one:
for i in $(seq 15); do curl -fsS http://localhost:8080/health && break; sleep 1; done; echo
# leader-health is unauthenticated: 200 if this node is the leader, 503 if a
# healthy follower. Either is fine — a 000/refused means it has not rejoined yet.
curl -si http://localhost:8080/api/v1/cluster/leader-health | head -1
```

Do **not** start the next node until the current one is back up.

**Step 3 — verify the whole cluster:**

- Each node answers `/health` and the UI loads on each `:8080`.
- Exactly one node returns `200` on `/api/v1/cluster/leader-health`; the others
  return `503` (healthy followers).
- In the web UI, the cluster page shows all three nodes with one leader.

## Rollback

Migrations are forward-only. If the new version misbehaves and **no** new
migration changed the schema, reinstall the previous `.deb` and restart:

```bash
sudo apt install -y -o Dpkg::Options::=--force-confold "./iris_<old-version>_amd64.deb"
sudo systemctl enable iris
sudo systemctl restart iris
```

In a cluster, roll back in the reverse order (app nodes first, datastore last).

If the upgrade **did** apply a schema migration that the old binary cannot use,
a rollback also requires restoring the database from the backup taken in step 0:

```bash
sudo -u postgres dropdb iris && sudo -u postgres createdb -O iris iris
gunzip -c "/var/lib/iris/iris-pre-<old-version>.sql.gz" | sudo -u postgres psql iris
```

Restore the database **before** starting the old binary, and in a cluster stop
`iris` on every node first so nothing writes during the restore.

## Notes

- **RPM hosts**: substitute `sudo dnf install ./iris-<ver>.x86_64.rpm` for the
  `apt install` step; everything else is the same.
- **Admin access via Cloudflare**: if you front the admin UI with the Load
  Balancer from [`cloudflare-tunnel.md`](./cloudflare-tunnel.md), no change is
  needed — its leader-health monitor keeps traffic on the leader throughout the
  rolling restart.
- **kumod**: this upgrades the control plane only. kumod/MTA nodes are upgraded
  by their own process and are unaffected.
