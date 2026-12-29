# From one node to a standby database

For an Iris that runs on **one node with one PostgreSQL**. The way has two parts, and you can stop after the first.

| You want | Do |
|---|---|
| only the new version | part 1. Nothing else changes |
| to keep Iris working if the node with the database is lost | parts 1 and 2 |
| the same, and you already have a cluster with one PostgreSQL | part 1 on every node, one after the other, then [the standby guide](standby-database.md) |
| PostgreSQL on all three nodes of a cluster, with the automatic switch | [this guide](upgrade-three-databases.md) instead |

In the examples the present node is `iris-1` with `10.0.0.11`; `iris-2` (`10.0.0.12`) gets the copy, `iris-3` is `10.0.0.13`.

## Part 1: the new version

Iris is away for some seconds. KumoMTA goes on sending.

1. **Back up the database and the secrets.** Without `IRIS_SECRET_KEY` the DKIM keys in the backup cannot be read:

   ```sh
   cd /tmp && sudo -u postgres pg_dump -Fc iris > ~/iris-before.dump
   sudo cp -a /etc/iris ~/iris-etc-before
   dpkg-query -W iris          # note the present version
   ```

   Copy both to another machine.

2. **Install and restart.** `VER` is the new version, without `v`:

   ```sh
   VER=...
   wget https://github.com/menta2k/iris-rs/releases/download/v$VER/iris_${VER}_amd64.deb
   sudo apt install ./iris_${VER}_amd64.deb
   sudo systemctl restart iris
   ```

   If it asks about `/etc/iris/iris.yaml`, keep your version (`N`).

3. **Check.** Sign in, open **Tools → Self Test**, and send a test mail. `journalctl -u iris -n 50` shows why if Iris does not start.

If you come from a version before v0.12, read the [release notes](release-notes.md) of those in between, and use **Apply config** once.

**Back:** install the earlier package with `sudo apt install --allow-downgrades ./iris_OLD_amd64.deb` and restart. From v0.14.0 back to v0.12 or v0.13, first [remove what the new version has added](upgrade-three-databases.md#going-back). For older versions, restore the backup too.

## Part 2: a cluster with a standby

### What it takes

- **Three nodes.** Two are not enough: more than half must agree before a configuration is applied or a database is used. The third can be small and needs no PostgreSQL.
- **PostgreSQL on `iris-2`**: same major version and same TimescaleDB as on `iris-1`, from the packages of Debian or Ubuntu.
- **Valkey on all three nodes**, as a cluster of six members. If it stays only on `iris-1`, a standby database does not help: mail events, suppressions and sending limits are lost together with that node.
- Between the nodes, but not from the internet: 5432 (database), 7000 (Iris), the two ports of each Valkey, 5000 (kumo-proxy).

Plan about 10 minutes in which nothing is applied. KumoMTA on `iris-1` stops once, for about a minute; mail that it holds stays in its spool.

### 1. Prepare the new nodes

On `iris-2` and `iris-3` install KumoMTA, Valkey and the same Iris package, but **do not start Iris yet**. Build the [Valkey cluster](deploy-bare-metal-cluster.md#4-install-the-valkey-cluster-all-three-nodes) over all three.

Keep the present Valkey on `iris-1` until step 5. If it uses port 6379, give the members of the cluster other ports, such as 7379 and 7380; each also needs that number plus 10000.

### 2. Make `iris-1` the first node of the cluster

Create a secret for the cluster with `openssl rand -hex 32`. In `/etc/iris/iris.env` on `iris-1` **change** the two Redis lines and **add** the rest. All other lines stay, also the database on `127.0.0.1`:

```sh
IRIS_REDIS_CLUSTER=true
IRIS_REDIS_ADDR=10.0.0.11:7379,10.0.0.12:7379,10.0.0.13:7379

IRIS_CLUSTER_ENABLED=true
IRIS_CLUSTER_NODE_ID=iris-1
IRIS_CLUSTER_PEERS=iris-1@http://10.0.0.11:7000,iris-2@http://10.0.0.12:7000,iris-3@http://10.0.0.13:7000
IRIS_CLUSTER_BIND=10.0.0.11:7000
IRIS_CLUSTER_SECRET=<the new secret>
IRIS_CLUSTER_ALLOW_INSECURE=true
IRIS_CLUSTER_DATA_DIR=/var/lib/iris/cluster
```

`IRIS_CLUSTER_ALLOW_INSECURE` permits `http://` between the nodes. Use it only in a private network.

> If your settings are in `iris.yaml` or in a systemd drop-in and not in `iris.env`, move the database address and the secrets to `iris.env`, and load it with `EnvironmentFile=/etc/iris/iris.env`. The commands `iris database …` read this file.

Events that wait in the old Valkey are not carried over, so let it run empty first:

```sh
sudo systemctl stop kumomta
```

Wait until **Workers** shows 0 *waiting* and 0 *unacknowledged* for every stream. Then:

```sh
sudo systemctl restart iris
sudo systemctl start kumomta
```

You can sign in. Applying is not possible until a second node runs.

### 3. Let the other nodes reach the database

Copy `/etc/iris/iris.env` to `iris-2` and `iris-3`, owner and rights included, and change there only `IRIS_CLUSTER_NODE_ID` and `IRIS_CLUSTER_BIND`. `IRIS_SECRET_KEY` and `IRIS_SESSION_SECRET` have to be the same everywhere. Copy `iris.yaml` too if you changed it.

Then add this line **on all three nodes**. It replaces the `127.0.0.1` in `IRIS_DATABASE_DSN`:

```sh
IRIS_DATABASE_HOSTS=10.0.0.11:5432,10.0.0.12:5432
```

On `iris-1`:

```sh
sudo iris database prepare --restart
```

It shows what it will do and asks. It gives the three nodes access in `pg_hba.conf`, makes PostgreSQL listen on the network and restarts it. Then, on `iris-1` first:

```sh
sudo systemctl enable iris && sudo systemctl restart iris
```

**Operations → Cluster Health** shows three nodes and one leader.

### 4. Say what belongs to which node

A single node did not need this. In a cluster, all nodes use every listener and every sending address that has no node:

- **Outbound → VMTAs**: set **Owner node** to `iris-1` for each present address. Otherwise the other nodes try to send from an address that they do not have.
- **Outbound → Listeners**: set **Scope** to `iris-1` where the host name or the address belongs to this node, and add listeners for the other nodes.
- **Certificates**: a listener names files. They have to exist on each node that uses it.

### 5. Connect KumoMTA, and apply

On `iris-2` and `iris-3`, one after the other:

```sh
sudo iris kumomta install
```

Then **Apply config**, and wait until **Cluster Health** shows every node *in sync*. Only now KumoMTA on `iris-1` uses the new Valkey as well, and the old one can be switched off.

On every node that owns sending addresses, `iris-1` included: `sudo iris proxy install`. See [kumo-proxy](cluster-egress-kumo-proxy.md).

### 6. Make the copy

On `iris-2`:

```sh
sudo iris database standby
```

`iris-1` goes on working meanwhile. Check on any node:

```
$ sudo iris database status
✓ 10.0.0.11:5432: primary
✓ 10.0.0.12:5432: standby, it has all recent changes
```

### 7. Try it

At a quiet time, on `iris-1`: `sudo iris database switchover`. Sign in, look at **Mail Logs**, then swap back with the same command on `iris-2`. Now you know that it works before you need it.

What to do when a node is really lost is in [the standby guide](standby-database.md#if-the-primary-is-lost). Send people to the web interface of a node that works, or put a [load balancer](deploy-bare-metal-cluster.md#9-put-the-load-balancer-in-front) in front.

## Back to one node

As long as the database is on `iris-1` (`sudo iris database status`; otherwise `switchover` first):

1. Stop Iris and KumoMTA on `iris-2` and `iris-3`, once KumoMTA there has sent its mail (**Maintenance**).
2. On `iris-1`, remove the lines `IRIS_CLUSTER_…` and `IRIS_DATABASE_HOSTS`, and let the Redis lines point to a single Valkey again. The members of a cluster cannot serve as one.
3. The database remembers the number of the last leader of the cluster, and refuses a single node with 409. **Only when Iris is off on the other nodes**, on `iris-1`:

   ```sh
   sudo systemctl stop iris
   cd /tmp && sudo -u postgres psql iris -c "UPDATE config_state SET epoch = 1 WHERE id = 1"
   sudo -u postgres psql -c "SELECT pg_drop_replication_slot('iris_standby')"
   sudo systemctl start iris
   ```

   The slot can only be removed once PostgreSQL on `iris-2` is off.
4. **Apply config**.
