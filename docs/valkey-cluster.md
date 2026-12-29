# From one Valkey to a cluster on three nodes

For a cluster of three Iris nodes that all use one Valkey. While that Valkey is away, Mail Logs stop, suppressed addresses are not checked, and mail of a warm-up can wait. After this, one node can be lost.

Each node gets two more Valkey instances, on ports 7379 and 7380. The present one stays until the end, so there is a way back. KumoMTA is off on all nodes for about a minute; other mail servers and most programs try again later. Nothing is lost from Mail Logs.

In the examples the nodes are `10.0.0.11`, `10.0.0.12` and `10.0.0.13`, and `eth1` is the internal network. The steps are for Debian and Ubuntu.

## Before you start

- **Cluster Health** shows all nodes *in sync*, and no change waits for **Apply config**: step 5 applies everything.
- `IRIS_REDIS_PASSWORD` is the same in `/etc/iris/iris.env` on all nodes. The new instances get this password. If your Valkey has none, add the line now with a new one (`openssl rand -hex 24`), and do not restart Iris before step 5; for the way back, remove it again.

## 1. Open the ports

Between the nodes: 7379, 7380, 17379 and 17380. With nftables, on each node, and also in `/etc/nftables.conf` so that it stays:

```sh
sudo nft insert rule inet filter input iifname "eth1" ip saddr 10.0.0.0/24 tcp dport { 7379, 7380, 17379, 17380 } accept
```

## 2. Install Valkey

On each node without Valkey. The instance that the package starts is not needed:

```sh
sudo apt install -y valkey-server
sudo systemctl disable --now valkey-server
```

**Not on the node with the present Valkey.**

## 3. Start two instances on each node

On all three nodes, as root:

```sh
bash <<'EOF'
set -eu
IP=$(ip -4 -o addr show ${NIC:-eth1} | awk '{print $4}' | cut -d/ -f1 | head -1)
PW=$(sed -n 's/^IRIS_REDIS_PASSWORD=//p' /etc/iris/iris.env | tr -d "\"'")
[ -n "$IP" ] && [ -n "$PW" ] || { echo "STOP: address or password not found"; exit 1; }
[ -e /usr/lib/systemd/system/valkey-server@.service ] || { echo "STOP: no valkey-server@.service"; exit 1; }
for P in 7379 7380; do
  C=/etc/valkey/valkey-$P.conf
  [ ! -e $C ] || { echo "STOP: $C exists already"; exit 1; }
  install -d -o valkey -g valkey -m 750 /var/lib/valkey/$P
  install -o valkey -g valkey -m 640 /dev/null $C
  cat > $C <<CONF
bind $IP 127.0.0.1
port $P
dir /var/lib/valkey/$P
logfile /var/log/valkey/valkey-server-$P.log
cluster-enabled yes
cluster-config-file nodes.conf
cluster-node-timeout 5000
appendonly yes
maxmemory-policy noeviction
requirepass "$PW"
masterauth "$PW"
CONF
done
mkdir -p /etc/systemd/system/valkey-server@.service.d /etc/systemd/system/kumomta.service.d
printf '[Unit]\nWants=network-online.target\nAfter=network-online.target\nStartLimitIntervalSec=0\n[Service]\nRestartSec=2\n' > /etc/systemd/system/valkey-server@.service.d/iris.conf
printf '[Unit]\nAfter=valkey-server@7379.service valkey-server@7380.service\n' > /etc/systemd/system/kumomta.service.d/valkey.conf
systemctl daemon-reload
systemctl enable --now valkey-server@7379 valkey-server@7380
sleep 2
for P in 7379 7380; do echo "$IP:$P $(REDISCLI_AUTH=$PW valkey-cli -h $IP -p $P ping)"; done
EOF
```

## 4. Form the cluster

On one node, as root:

```sh
export REDISCLI_AUTH=$(sed -n 's/^IRIS_REDIS_PASSWORD=//p' /etc/iris/iris.env | tr -d "\"'")
valkey-cli --cluster create 10.0.0.11:7379 10.0.0.12:7379 10.0.0.13:7379 10.0.0.11:7380 10.0.0.12:7380 10.0.0.13:7380 --cluster-replicas 1
sleep 5; valkey-cli -p 7379 cluster info | head -1
```

It has to end with `cluster_state:ok`. Until here nothing uses the new cluster.

## 5. Change over

At a quiet time.

1. **Stop KumoMTA on all three nodes**, and keep Iris from starting it too early. Otherwise events go to the old Valkey, where nobody reads them any more:

   ```sh
   mkdir -p /run/systemd/system/kumomta.service.d
   printf '[Unit]\nConditionPathExists=!/run/hold-kumomta\n' > /run/systemd/system/kumomta.service.d/hold.conf
   touch /run/hold-kumomta; systemctl daemon-reload; systemctl stop kumomta
   ```

2. **Wait** until **Workers** shows 0 *waiting* and 0 *unacknowledged* for every stream.
3. **On all three nodes**, the same lines everywhere:

   ```sh
   cp -a /etc/iris/iris.env /etc/iris/iris.env.before-valkey
   sed -i 's/^IRIS_REDIS_ADDR=.*/IRIS_REDIS_ADDR=127.0.0.1:7379,10.0.0.11:7379,10.0.0.12:7379,10.0.0.13:7379/' /etc/iris/iris.env
   grep -q '^IRIS_REDIS_CLUSTER=' /etc/iris/iris.env || echo 'IRIS_REDIS_CLUSTER=true' >> /etc/iris/iris.env
   systemctl restart iris
   ```

   `127.0.0.1` has to be first: KumoMTA gets only the first address, the same on all nodes. This way each one starts with the Valkey of its own node.

4. **Apply config**, on the node that is the leader. Then check on all three nodes that this shows a number above 0:

   ```sh
   F=$(systemctl show iris -p Environment | grep -o 'IRIS_KUMOMTA_CONFIG_PATH=[^ ]*' | cut -d= -f2)
   grep -c '127.0.0.1:7379' "$F"
   ```

5. **Start KumoMTA on all three nodes**:

   ```sh
   rm -r /run/hold-kumomta /run/systemd/system/kumomta.service.d
   systemctl daemon-reload; systemctl start kumomta
   ```

Send a test mail and look for it in **Mail Logs**. The suppression list is copied from the database by itself.

**Back**: do step 5 once more, but in 5.3 restore `iris.env.before-valkey` instead. In 5.4 the old address has to appear.

## 6. Switch the old Valkey off

After some days. First see whether something else uses it, such as rspamd:

```sh
valkey-cli -p 6379 client list
```

If it lists only this command: `systemctl disable --now valkey-server`

## After a node was away

Valkey goes on by itself after about 10 seconds. But then one node has two of the three main instances, and if exactly that one is lost next, Valkey stops. So once the lost node is back and every member has answered for a minute, Iris gives it a main instance again. Nothing is lost by this.

**Operations → Cluster Health** shows each member, and *works* next to **Cluster** when everything is in order. Self Test checks the same.

v0.14.0 and older versions do not do this. There, run on the returned node, as root:

```sh
export REDISCLI_AUTH=$(sed -n 's/^IRIS_REDIS_PASSWORD=//p' /etc/iris/iris.env | tr -d "\"'")
valkey-cli -p 7379 cluster failover
```
