# A standby copy of the database

Without PostgreSQL nobody can sign in to Iris, although mail goes on. With this, a second node holds a copy of the database that is always up to date, and one command makes it the primary. It needs no other service: PostgreSQL copies the data, and Iris finds the primary by itself.

With a third server, Iris can also switch by itself: see [The automatic switch](#the-automatic-switch-with-three-servers).

## What you need

- A cluster of Iris nodes, all with this version. With three nodes one of them can be lost. With a single node, start with [this guide](upgrade-single-node.md).
- PostgreSQL from the packages of Debian or Ubuntu on two of the nodes, **with the same major version, and the same version of TimescaleDB**. `SELECT extversion FROM pg_extension WHERE extname = 'timescaledb'` shows it on the primary.
- The PostgreSQL port open between all Iris nodes, but not to the internet.
- On the second node free space for the database, plus 20 % and 1 GB.

- The data of PostgreSQL in an ordinary folder on both, not in one that is a link or a disk of its own.

Make a backup first. A standby is no backup: what is deleted by mistake is deleted there too.

## Setting it up

Here `10.0.0.11` is the primary and `10.0.0.12` the second server.

1. On **every** node, add both servers to `/etc/iris/iris.env`, in the same order and spelling. Do not restart Iris yet:

   ```sh
   IRIS_DATABASE_HOSTS=10.0.0.11:5432,10.0.0.12:5432
   ```

   They replace the host in `IRIS_DATABASE_DSN`; user, password and database stay.

2. On the primary:

   ```sh
   sudo iris database prepare
   ```

   If PostgreSQL does not listen on the network yet, it says so. Then use `--restart`.

3. On every node, one after the other: `sudo systemctl restart iris`

4. On the second server:

   ```sh
   sudo iris database standby
   ```

   If PostgreSQL there already holds other databases, it stops. With `--replace` they are kept in a folder beside the new data, but are not available then.

5. `sudo iris database status` on any node shows both. So do the dashboard and Self Test.

Memory settings such as `shared_buffers` are not copied. Set them on the second server as on the primary.

## The automatic switch, with three servers

With PostgreSQL on all three nodes, Iris makes a standby the primary if the primary is lost, and repairs the old one when it comes back. It is off until you turn it on.

**What to expect**

- Iris waits 15 seconds, then switches. Nobody can use the web interface for about 25 to 50 seconds, in bad cases a minute. Mail goes on.
- **Nothing that Iris has confirmed is lost.** Each change waits until one of the two standbys has it, which takes about as long as a ping between the servers. If both standbys are away, nobody can sign in or change anything until one is back. Mail goes on.
- It switches only if more than half of the Iris nodes do not reach the primary, and only if both other servers answer. So it handles the loss of one server. After a second loss, nothing is switched.
- A restart of Iris, or of PostgreSQL within 15 seconds, switches nothing.
- The leader role of Iris follows the primary after a minute.

**What you need in addition**: PostgreSQL 15 or later with the same version on all three nodes, an Iris node on each of them, and on each the space for the whole database plus 20 % and 1 GB. All Iris nodes must have this version.

If you come from an older version with one PostgreSQL, follow [this guide](upgrade-three-databases.md).

1. Name all three servers in `IRIS_DATABASE_HOSTS` on every node, as [above](#setting-it-up).
2. On the primary: `sudo iris database prepare --restart`. This restarts PostgreSQL once, for a setting that a repair needs. Do this too if you already have a standby.
3. On every node, one after the other: `sudo systemctl restart iris`
4. On each of the two others: `sudo iris database standby`. An existing standby of two servers needs `sudo iris database rejoin` instead.
5. When `sudo iris database status` shows both as standbys: `sudo iris database auto on`, on any node. It checks everything first, and says what is missing.

`sudo iris database auto off` turns it off again. Do this before you change or remove a server.

**When a server comes back** after a switch, Iris repairs it within about a minute: it fetches only the differences, or copies everything if that is not possible. Changes that only this server had are removed there. These were never confirmed. If you stopped PostgreSQL yourself with `systemctl stop`, Iris leaves it alone until you start it.

**Planned maintenance**: `sudo iris database switchover` on any node, if you want to move the primary away first.

**What it does not cover**

- If the Iris nodes reach the primary but both standbys do not, changes wait and nothing is switched. Self Test shows it.
- If more than half of the Iris nodes are lost, nobody can decide. If you are sure that the primary is off: `sudo iris database auto off --force`, or without a majority `sudo iris database promote --force`.
- A mistake, such as a deleted rule, is on all three at once. Keep making backups.

**An older version of Iris cannot start any more on a node once this was on**, because it does not know these entries in `cluster.data_dir`.

## If the primary is lost

This is for two servers, or if the automatic switch is off.


1. If it only restarts, wait: Iris goes on by itself, and nothing is lost.
2. If it stays away, on the standby: `sudo iris database promote`. Iris uses it within about 15 seconds.
3. When the old server is back, run there: `sudo iris database rejoin`. Until then there is no standby. Iris ignores the old data also if that PostgreSQL runs.

`promote` refuses if the primary still answers to any Iris node, and if fewer than half of the nodes answer. `--force` skips this. Use it only if you are sure that the old primary is off, or in a cluster of two nodes.

What was written in the last moment before a crash can be missing, usually less than a second.

## Before maintenance

On the primary: `sudo iris database switchover`. It swaps both without losing anything, and takes some seconds. Then restart the server. To swap back, run the same on the other one.

## Updates of PostgreSQL

- **Minor versions** (16.4 to 16.5): first the standby, then `switchover`, then the other one.
- **TimescaleDB**: install the new version on both servers before `ALTER EXTENSION timescaledb UPDATE`.
- **Major versions** (16 to 17): the copy has to be made again. Upgrade the primary, install the new version on the standby, then `prepare` and `standby`.

## If something is wrong

| What you see | What to do |
|---|---|
| the standby is behind for minutes | Look at `/var/log/postgresql` there. If it was away for more than 10 GB of changes, run `sudo iris database rejoin` there |
| `fewer than half of the Iris nodes confirm it` | Start the other Iris nodes, or open the port of `cluster.bind`. A node does not use a primary alone, because another node may know of a newer one |
| `only an outdated primary answers` | Start the other server. If it is lost for ever, its data is lost too: on the old one `sudo iris database promote --force` does not help, because Iris knows that there was a newer one. Remove `database.json` from `cluster.data_dir` on all nodes while Iris is stopped everywhere |
| `the two servers hold different databases` | The second server has a database with the same name and login. Stop PostgreSQL there, start Iris, then run `sudo iris database standby --replace` there |
| `the data here is not older than that of the primary` | Something was written here that the primary may not have. Look at it first. `standby --replace` keeps it in another folder |
| `cluster.secret` was changed | Run `prepare` on the primary, then `rejoin` on the standby. The login for the copy depends on the secret |

## What the commands change

- The role `iris_replication`, which may replicate and call `pg_promote`, but read no table by a query. It can copy **everything in this PostgreSQL**, also other databases, and its password follows from `cluster.secret`. So whoever has this secret and reaches the port from one of the two servers has all data.
- `/etc/postgresql/VERSION/main/conf.d/iris.conf`, `iris.pgpass` and a marked part at the top of `pg_hba.conf`.
- The connection for the copy is encrypted only if PostgreSQL has a certificate (`ssl = on`, the default of Debian and Ubuntu), and the certificate is not checked. Use a private network: somebody who can pose as one of the servers there could get the password of this role.
- With three servers: `ALTER SYSTEM` settings for the primary that each standby follows, and `synchronous_standby_names` while the automatic switch is on. The schema `iris_switch` in the database of Iris, with one row.
- The units `iris-database-repair.socket` and `iris-database-repair@.service`. Iris itself is not root. It can only start `iris database repair` through them, which checks again whether a repair is right. It uses a copy of the configuration in `/etc/iris-database`, which only root can read or change. After a change of `cluster.secret`, `cluster.peers` or the database servers, renew it: `prepare` on the primary, `rejoin` on the others.
- The slot `iris_standby`, or with three servers one for each standby, such as `iris_10_0_0_12`. Each keeps at most 10 GB for a standby that is away.
- `database.json` in `cluster.data_dir` of each node: the newest timeline of the database.

To go back to one server: remove `IRIS_DATABASE_HOSTS` on all nodes, make `IRIS_DATABASE_DSN` point to the primary, restart Iris, stop PostgreSQL on the other server, and on the primary run `SELECT pg_drop_replication_slot('iris_standby')`.
