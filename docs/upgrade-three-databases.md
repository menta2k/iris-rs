# From one database to three, in a cluster of three nodes

For a cluster of three Iris nodes, **v0.12.0 or later**, with one PostgreSQL. At the end each node has its own PostgreSQL, and Iris moves the database by itself if the primary is lost. That needs v0.14.0.

Part 1 installs the new version, part 2 adds the two databases, part 3 turns the automatic switch on. You can stop after each part.

In the examples PostgreSQL runs on `iris-1` (`10.0.0.11`); the others are `iris-2` (`10.0.0.12`) and `iris-3` (`10.0.0.13`). Mail goes on all the time. The web interface is away for some seconds when PostgreSQL restarts in step 5, and in step 9.

## Before you start

- **Version of Iris**, on each node: `dpkg-query -W iris`
- **PostgreSQL 15 or later** from the packages of Debian or Ubuntu, with its data in the usual folder. On `iris-1`:

  ```sh
  cd /tmp
  sudo -u postgres psql iris -Atc "SHOW server_version" \
    -c "SELECT extversion FROM pg_extension WHERE extname = 'timescaledb'" \
    -c "SELECT pg_size_pretty(pg_database_size('iris'))"
  pg_lsclusters
  ```

  Note the version of PostgreSQL, the version of TimescaleDB and the size.
- **Disk**: `iris-2` and `iris-3` need the size of the database plus 20 % and 1 GB. Later a repair can need this on `iris-1` too.
- **Valkey on all three nodes** as a cluster. If it is only on `iris-1`, mail events and the suppression list still depend on that node: see [From one Valkey to a cluster](valkey-cluster.md). You can do this before or after.
- **Settings in `/etc/iris/iris.env`**: `systemctl cat iris | grep EnvironmentFile` shows this file. The commands `iris database …` read it.

## Part 1: the new version

1. **Back up** on `iris-1`, and copy both to another machine. Without `IRIS_SECRET_KEY` from `/etc/iris` the DKIM keys in the backup cannot be read:

   ```sh
   cd /tmp && sudo -u postgres pg_dump -Fc iris > ~/iris-before.dump
   sudo cp -a /etc/iris ~/iris-etc-before
   ```

2. **Install on one node after the other**, all three in one go:

   ```sh
   VER=0.14.0
   wget https://github.com/menta2k/iris-rs/releases/download/v$VER/iris_${VER}_amd64.deb
   sudo apt install ./iris_${VER}_amd64.deb
   sudo systemctl restart iris
   ```

   If it asks about `/etc/iris/iris.yaml`, keep your version (`N`). Sign in on this node before you go to the next.

   > Do not leave it half done. The first new node adds two tables, and **an older Iris does not start any more after that**. The old ones that still run go on, but log `unknown alert kind`.

3. **Check**: **Operations → Cluster Health** shows three nodes and one leader, **Tools → Self Test** is good, and a test mail arrives.

## Part 2: a database on each node

4. **Install PostgreSQL on `iris-2` and `iris-3`**: the same major version and exactly the same TimescaleDB as on `iris-1`, from the same package sources (`/etc/apt/sources.list.d` on `iris-1`). For PostgreSQL 16:

   ```sh
   sudo apt install postgresql-16
   apt-cache madison timescaledb-2-postgresql-16      # find the version from above
   V=...                                              # as it is shown there, all of it
   sudo apt install timescaledb-2-postgresql-16=$V timescaledb-2-loader-postgresql-16=$V
   ```

   Create no user and no database: everything is copied. Then, on all three nodes, keep an update from changing only one of them:

   ```sh
   sudo apt-mark hold timescaledb-2-postgresql-16 timescaledb-2-loader-postgresql-16
   ```

   **Open port 5432** between the three nodes, and only there. With nftables, in the `input` chain on each node:

   ```
   ip saddr { 10.0.0.11, 10.0.0.12, 10.0.0.13 } tcp dport 5432 accept
   ```

5. **Name the three servers.** On **every** node add this line to `/etc/iris/iris.env`, the same everywhere, with the present database first. Do not restart Iris yet:

   ```sh
   IRIS_DATABASE_HOSTS=10.0.0.11:5432,10.0.0.12:5432,10.0.0.13:5432
   ```

   It replaces the host in `IRIS_DATABASE_DSN`; user, password and database stay.

   Then on `iris-1`. This restarts PostgreSQL once:

   ```sh
   sudo iris database prepare --restart
   ```

6. **Restart Iris** on one node after the other, and sign in on each: `sudo systemctl restart iris`

7. **Make the copies**, on `iris-2` and then on `iris-3`. `iris-1` goes on working:

   ```sh
   sudo iris database standby
   ```

   Settings such as `shared_buffers` are not copied. Set them as on `iris-1`, because each server can become the primary.

   Check on any node:

   ```
   $ sudo iris database status
   ✓ 10.0.0.11:5432: primary
   ✓ 10.0.0.12:5432: standby, it has all recent changes
   ✓ 10.0.0.13:5432: standby, it has all recent changes
     the automatic switch is off
   ```

## Part 3: the automatic switch

8. **Turn it on**, on any node. **After this there is no way back to an older version**, so let part 2 run for some days first if you want to be careful:

   ```sh
   sudo iris database auto on
   ```

   It checks everything first, and says what is missing. From now on each change waits until one of the two standbys has it.

9. **Try it** at a quiet time: `sudo iris database switchover`. After about ten seconds another server is the primary, and within a minute `iris-1` follows it. The leader role of Iris moves there too.

   Then try a real loss: restart the node with the primary (`sudo reboot`). If it is away for more than 15 seconds, another one takes over after about 25 to 50 seconds, and the restarted one is repaired by itself.

Send people to a node that works, for example with a [load balancer](deploy-bare-metal-cluster.md#9-put-the-load-balancer-in-front). An address that points only to `iris-1` is still away together with `iris-1`.

**From now on**: turn the switch off with `sudo iris database auto off` before you change or remove a database server. Keep making backups, because a deleted rule is deleted on all three. A backup job on `iris-1` also has to work when `iris-1` is a standby or is away. More is in [the standby guide](standby-database.md).

## Going back

**After part 1**, to the earlier version, without losing data:

1. On all three nodes: `sudo systemctl stop iris`
2. On `iris-1`, remove what v0.14.0 has added:

   ```sh
   cd /tmp && sudo -u postgres psql -v ON_ERROR_STOP=1 -1 iris <<'SQL'
   DELETE FROM alert_rules WHERE kind = 'database_moved';
   DROP TABLE database_switches, database_repairs;
   DELETE FROM _sqlx_migrations WHERE version = 42;
   SQL
   ```

3. On each node: `sudo apt install --allow-downgrades ./iris_OLD_amd64.deb`, then `sudo systemctl start iris`

**After part 2**, stay on v0.14.0 and leave the switch off. The two copies do no harm.

## If a step refuses

| What you see | What to do |
|---|---|
| `migration 42 was previously applied but is missing` | This node still has the older version: install v0.14.0 |
| `the primary uses TimescaleDB …: install the same version here` | Install exactly that version on this node |
| `PostgreSQL here already holds databases` | Look at what they are. `standby --replace` keeps them in another folder, but they are not available then |
| `… GB are free, but the copy needs …` | Make room on this node |
| a server gives `no answer` in `status` | Check that PostgreSQL runs there and that port 5432 is open: `timeout 5 bash -c '</dev/tcp/10.0.0.12/5432' && echo open` |
