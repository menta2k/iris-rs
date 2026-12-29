# PostgreSQL that survives the loss of a node

With one PostgreSQL, losing its node takes the web interface, the API and Mail Logs with it. Mail
keeps flowing. This guide turns that PostgreSQL into three copies, one on each node: a primary, and
two standbys of which one takes over by itself. No change of Iris is needed.

| | iris-1 | iris-2 | iris-3 |
|---|---|---|---|
| PostgreSQL, run by Patroni | primary (the one you have) | standby | standby |
| etcd: decides who is primary | yes | yes | yes |
| HAProxy on `127.0.0.1:5433`: leads Iris to the primary | yes | yes | yes |

**What you get.** Any one node can fail. If it is that of the primary, a standby takes over, usually
within a minute, and Iris continues by itself. Nothing that was saved is lost: replication is
synchronous, so a change counts as saved only when a standby has it too.

**What you do not get.**

- Protection from deleting something by mistake: the standbys repeat it. Keep making backups.
- Three servers that all accept changes. PostgreSQL has one primary, and HAProxy finds it.
- Service with two nodes down. PostgreSQL then becomes read-only, so that there are never two
  primaries.
- The speed of a single server for every change: each waits for the network to one standby. Between
  nodes in one data centre that is well below a millisecond. Do not spread them over distant places.

Valkey has to survive the loss of a node too: three masters, each with a replica **on another
node**. See [step 4 of the cluster guide](./deploy-bare-metal-cluster.md).

The commands are for Debian and Ubuntu with the packages of PostgreSQL (`apt.postgresql.org`) and
TimescaleDB. Run them as root (`sudo -i`). Plan half an hour. PostgreSQL is away for less than a
minute in step 5, and Iris restarts in step 8.

Tested on Ubuntu 24.04 with PostgreSQL 16, TimescaleDB 2.32, Patroni 5.0 and etcd 3.4, in containers:
after the node of the primary was cut off, Iris worked again after 40 seconds, and no confirmed
change was missing.

## 1. Before you start

**Space.** Each node needs as much as the primary has now, and room for the changes that a missing
standby has to catch up with (10 GB below). At 200,000 messages a day, 90 days of Mail Logs
take about 6 GB if they are compressed after 7 days. Without a policy for `mail_records` under
**Operations → Retention** they are kept for ever, so set one first.

**Versions.** All three servers need the same major version of PostgreSQL and exactly the same version of
TimescaleDB. On iris-1:

```sh
dpkg -l | awk '/^ii +(postgresql-[0-9]+|timescaledb-2-postgresql-[0-9]+) /{print $2, $3}'
pg_lsclusters
```

`pg_lsclusters` has to show one cluster called `main`, with its data in
`/var/lib/postgresql/<version>/main`. If yours is elsewhere, or is not from these packages, change
the paths in step 5.

**Backup.** On iris-1. Copy the file to another machine:

```sh
install -d -m 0700 -o postgres -g postgres /var/backups/iris-pg
sudo -u postgres pg_dump -Fc -f /var/backups/iris-pg/before-cluster.dump iris
ls -lh /var/backups/iris-pg
```

`pg_dump` may warn about circular foreign keys of TimescaleDB. That is expected.

**Settings.** Create this file on iris-1, with the private addresses of your nodes and your version
of PostgreSQL:

```sh
umask 077
cat > /root/pg-cluster.env <<END
N1=10.0.0.11
N2=10.0.0.12
N3=10.0.0.13
PGV=16
REPL_PW=$(openssl rand -hex 24)
SUPER_PW=$(openssl rand -hex 24)
API_PW=$(openssl rand -hex 24)
END
```

Copy it to `/root/pg-cluster.env` on iris-2 and iris-3, with `chmod 600`. Then load it **on each
node**, with the name and address of that node, and again whenever you open a new shell:

```sh
. /root/pg-cluster.env
NODE=iris-1 IP=$N1        # iris-2: NODE=iris-2 IP=$N2    iris-3: NODE=iris-3 IP=$N3
```

## 2. Firewall

Open these ports between the three nodes, and to nobody else. Whoever reaches etcd can decide which
server is the primary.

| Port | On | For |
|---|---|---|
| 2379, 2380 | iris-1, iris-2, iris-3 | etcd |
| 5432 | iris-1, iris-2, iris-3 | PostgreSQL |
| 8008 | iris-1, iris-2, iris-3 | Patroni: HAProxy asks it who is primary |

With nftables, add this line to the `input` chain in `/etc/nftables.conf` on each node, **above** any
rule that drops, check it with `nft -c -f /etc/nftables.conf`, and load it with
`systemctl reload nftables`:

```
ip saddr { 10.0.0.11, 10.0.0.12, 10.0.0.13 } tcp dport { 2379, 2380, 5432, 8008 } accept
```

## 3. etcd, on all three nodes

If a node already runs an etcd for something else, stop here: this replaces its settings.

```sh
apt-get install -y etcd-server etcd-client
systemctl stop etcd
cat > /etc/default/etcd <<END
ETCD_NAME=$NODE
ETCD_DATA_DIR=/var/lib/etcd/iris-pg
ETCD_LISTEN_PEER_URLS=http://$IP:2380
ETCD_LISTEN_CLIENT_URLS=http://$IP:2379,http://127.0.0.1:2379
ETCD_INITIAL_ADVERTISE_PEER_URLS=http://$IP:2380
ETCD_ADVERTISE_CLIENT_URLS=http://$IP:2379
ETCD_INITIAL_CLUSTER=iris-1=http://$N1:2380,iris-2=http://$N2:2380,iris-3=http://$N3:2380
ETCD_INITIAL_CLUSTER_STATE=new
ETCD_INITIAL_CLUSTER_TOKEN=iris-pg
ETCD_AUTO_COMPACTION_RETENTION=24
END
systemctl enable etcd
systemctl start etcd
```

The first node waits for a second one, so start them shortly after each other. Then, on any node:

```sh
ETCDCTL_API=3 etcdctl --endpoints=http://$N1:2379,http://$N2:2379,http://$N3:2379 endpoint health
```

All three have to be `healthy`.

## 4. Packages for the database

**On iris-2 and iris-3**, install PostgreSQL and TimescaleDB in the versions that step 1 showed. For an exact
version, write `package=version`:

```sh
apt-get install -y postgresql-$PGV timescaledb-2-postgresql-$PGV
```

**On all three nodes**, install Patroni, and keep `apt upgrade` from updating only one of the
servers:

```sh
apt-get install -y patroni
apt-mark hold postgresql-$PGV timescaledb-2-postgresql-$PGV timescaledb-2-loader-postgresql-$PGV
```

Patroni does not start yet, because it has no configuration.

**On iris-1**, create the user for replication, and give `postgres` a password. Patroni needs it to
bring a former primary back:

```sh
sudo -u postgres psql -v ON_ERROR_STOP=1 <<END
SET password_encryption = 'scram-sha-256';
CREATE ROLE replicator WITH REPLICATION LOGIN PASSWORD '$REPL_PW';
ALTER ROLE postgres PASSWORD '$SUPER_PW';
END
```

**Copy the settings of PostgreSQL** from iris-1 to iris-2 and iris-3, so that they have the same memory
and connections: `/etc/postgresql/<version>/main/postgresql.conf`, and the files in `conf.d` next to
it if there are any. Keep `postgres` as the owner. If a node has less memory than iris-1, lower
`shared_buffers` there.

## 5. Patroni takes over the database

**On all three nodes**, write its configuration:

```sh
cat > /etc/patroni/config.yml <<END
scope: iris
namespace: /iris-pg/
name: $NODE

etcd3:
  hosts: [$N1:2379, $N2:2379, $N3:2379]

restapi:
  listen: $IP:8008
  connect_address: $IP:8008
  authentication: { username: patroni, password: $API_PW }

# Only read when the cluster is new. Later: patronictl edit-config
bootstrap:
  dcs:
    ttl: 30
    loop_wait: 10
    retry_timeout: 10
    maximum_lag_on_failover: 16777216
    # A change counts as saved when any one of the standbys has it.
    synchronous_mode: quorum
    synchronous_node_count: 1
    # The primary stays primary without etcd, as long as it reaches both standbys.
    failsafe_mode: true
    postgresql:
      use_pg_rewind: true
      use_slots: true
      parameters:
        shared_preload_libraries: timescaledb
        wal_level: replica
        hot_standby: "on"
        wal_log_hints: "on"
        max_wal_senders: 10
        max_replication_slots: 10
        # A standby that is away for long must not fill the disk of the primary.
        max_slot_wal_keep_size: 10GB

postgresql:
  listen: $IP,127.0.0.1:5432
  connect_address: $IP:5432
  data_dir: /var/lib/postgresql/$PGV/main
  config_dir: /etc/postgresql/$PGV/main
  bin_dir: /usr/lib/postgresql/$PGV/bin
  pgpass: /var/lib/postgresql/.pgpass-patroni
  use_unix_socket: true
  authentication:
    superuser: { username: postgres, password: $SUPER_PW }
    replication: { username: replicator, password: $REPL_PW }
  parameters:
    unix_socket_directories: /var/run/postgresql
  # Replaces pg_hba.conf. Add your own lines here, not there.
  pg_hba:
    - local all all peer
    - host all all 127.0.0.1/32 scram-sha-256
    - host replication replicator 127.0.0.1/32 scram-sha-256
    - hostssl iris iris $N1/32 scram-sha-256
    - hostssl iris iris $N2/32 scram-sha-256
    - hostssl iris iris $N3/32 scram-sha-256
    - host all postgres $N1/32 scram-sha-256
    - host all postgres $N2/32 scram-sha-256
    - host all postgres $N3/32 scram-sha-256
    - host replication replicator $N1/32 scram-sha-256
    - host replication replicator $N2/32 scram-sha-256
    - host replication replicator $N3/32 scram-sha-256
END
chown postgres:postgres /etc/patroni/config.yml
chmod 600 /etc/patroni/config.yml
```

If other programs use this PostgreSQL, or your database or its user is not called `iris`, change
`pg_hba` first.

**On iris-1.** From here PostgreSQL is away until Patroni has started it:

```sh
echo manual > /etc/postgresql/$PGV/main/start.conf
systemctl disable postgresql
systemctl stop postgresql@$PGV-main
systemctl enable patroni
systemctl start patroni
```

```sh
patronictl -c /etc/patroni/config.yml list
```

Go on when iris-1 is `Leader` and `running`. If it does not get there, look at
`journalctl -u patroni` and [go back](#going-back), without the part for the
standbys. Your data has not been changed.

**On iris-2, and when it is done on iris-3.** Its own database was only just created by the package and is empty. It is moved
aside, and Patroni copies that of iris-1:

```sh
echo manual > /etc/postgresql/$PGV/main/start.conf
systemctl disable postgresql
systemctl stop postgresql@$PGV-main
mv /var/lib/postgresql/$PGV/main /var/lib/postgresql/$PGV/main.empty
systemctl enable patroni
systemctl start patroni
```

`patronictl -c /etc/patroni/config.yml list` has to show the node as `Quorum Standby`, `streaming`,
with a lag of 0. That can take half a minute after the copy. Copying takes about as long as copying a
file of that size between the nodes.

## 6. HAProxy, on all three nodes

It listens only on the node itself. Port 5433, because kumo-proxy uses 5000 and PostgreSQL 5432.

```sh
apt-get install -y haproxy
cat >> /etc/haproxy/haproxy.cfg <<END

# PostgreSQL of Iris: always the primary.
listen iris_postgres
    bind 127.0.0.1:5433
    mode tcp
    option tcplog
    option clitcpka
    option srvtcpka
    timeout client 24h
    timeout server 24h
    option httpchk GET /primary
    http-check expect status 200
    default-server inter 3s fall 3 rise 2 on-marked-down shutdown-sessions
    server iris-1 $N1:5432 check port 8008
    server iris-2 $N2:5432 check port 8008
    server iris-3 $N3:5432 check port 8008
END
haproxy -c -f /etc/haproxy/haproxy.cfg
systemctl enable haproxy
systemctl restart haproxy
```

Warnings that a server is down are normal for the standbys.

## 7. Check the way to the database

On each node, before Iris uses it. It asks for the password of the user `iris`:

```sh
psql "host=127.0.0.1 port=5433 user=iris dbname=iris sslmode=require" -c "SELECT inet_server_addr(), pg_is_in_recovery()"
```

It has to answer with the address of the primary, and `f`.

## 8. Iris uses it

On each node, **one after the other**. The address of the database is in `/etc/iris/iris.env`
(`IRIS_DATABASE_DSN`), or in `iris.yaml` under `data.database.dsn`. Only the host and the port
change:

```sh
cp -p /etc/iris/iris.env /etc/iris/iris.env.before-cluster
sed -i -E '/^IRIS_DATABASE_DSN=/ s#@[^/@]+/#@127.0.0.1:5433/#' /etc/iris/iris.env
diff <(sed 's#://[^@]*@#://…@#' /etc/iris/iris.env.before-cluster) <(sed 's#://[^@]*@#://…@#' /etc/iris/iris.env)
systemctl restart iris
```

`diff` shows one changed line, without the password. Go on with the next node when the dashboard
shows this one as healthy.

## 9. Test it

**A planned change of the primary**, on any node:

```sh
patronictl -c /etc/patroni/config.yml switchover iris --leader iris-1 --candidate iris-2 --force
```

After some seconds sign in to Iris, look at Mail Logs, and use **Apply config**. Then change back
the same way, with the names exchanged.

**A failure.** Choose a quiet time, and turn off the node of the primary. Open Iris on another node
or through your load balancer. It should work again within about a minute. Then turn the node on: it
becomes a standby by itself. `patronictl … list` has to show it as `streaming`.

## Daily work

`P="patronictl -c /etc/patroni/config.yml"` saves typing.

| To | Do |
|---|---|
| see the state | `$P list` |
| restart PostgreSQL | `$P restart iris` – never `systemctl restart postgresql` |
| change a setting | `$P edit-config` – not `postgresql.conf`, which is only the base |
| change who may connect | `pg_hba` in `/etc/patroni/config.yml` on all three, then `$P reload iris` |
| work on the database without failover | `$P pause`, and `$P resume` after it |
| copy a broken standby anew | `$P reinit iris iris-2` – with the name of the **broken standby** |

**Watch** the state and lag in `patronictl list`, the disks of all three, and `endpoint health` of
etcd. A standby that has been missing for weeks protects nobody.

**Backups.** Run `pg_dump` every day on one node, and copy the file away from all three. To restore, create an empty database, and in it:

```sql
CREATE EXTENSION timescaledb;
SELECT timescaledb_pre_restore();
-- in the shell: pg_restore -d <database> <file>
SELECT timescaledb_post_restore();
```

The version of TimescaleDB has to be the one of the backup. Try it once with a database of another
name.

**Updates of PostgreSQL within a major version.** First one standby, then the other:
`apt-mark unhold`, install, and `$P restart iris <standby>`. Then `switchover`, and the same for the
former primary. Hold them again.

**Updates of TimescaleDB.** Install the new package on **all** servers first, restart them with
`$P restart iris`, and only then run `ALTER EXTENSION timescaledb UPDATE` in the database, as the
first command of a new `psql -X`.

**Order of starting after everything was off.** Any. Nothing works until two of the three etcd are
up.

### If both standbys are missing

Patroni then lets the primary continue without waiting for one, if it is still allowed to be primary.
`synchronous_mode_strict` would make every change wait instead. Mail Logs and sign-in would stop,
so this guide leaves it off.

## If something is wrong

| What you see | Why, and what to do |
|---|---|
| No `Leader`, PostgreSQL is read-only | Fewer than two etcd are up. Start them; Patroni continues by itself |
| A standby is not `streaming`, or its lag grows | `journalctl -u patroni` there. If it was away for longer than 10 GB of changes: `reinit` |
| Iris: `database connect` errors on one node | HAProxy there: `systemctl status haproxy`, and step 7 |
| `no pg_hba.conf entry` | The address or the user is missing under `pg_hba` in `/etc/patroni/config.yml` |
| A former primary does not come back | `$P reinit iris <node>`. **Never** start it with `systemctl start postgresql` |

## Going back

To one PostgreSQL without Patroni. **First on the two standbys**, so that none of them takes over:

```sh
systemctl disable patroni
systemctl stop patroni
```

`patronictl -c /etc/patroni/config.yml list` on the remaining node has to show only the `Leader`
(wait half a minute). Then **on that node**. Stopping Patroni also stops PostgreSQL, which then
starts without it:

```sh
systemctl disable patroni
systemctl stop patroni
cp -p /etc/postgresql/$PGV/main/postgresql.base.conf /etc/postgresql/$PGV/main/postgresql.conf
echo auto > /etc/postgresql/$PGV/main/start.conf
systemctl enable postgresql
systemctl start postgresql@$PGV-main
```

`pg_hba.conf` keeps the lines from Patroni. Then give Iris on each node the address of this server
again. If it is iris-1, that is `/etc/iris/iris.env.before-cluster`. Restart Iris.
