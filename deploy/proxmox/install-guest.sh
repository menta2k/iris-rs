#!/usr/bin/env bash
# Install the iris-rs KumoMTA control plane on a minimal Ubuntu 24.04 VM, as a
# single node or as one node of a cluster.
#
# iris-vm.sh runs this inside each VM it creates. It also runs on its own, as
# root, on a fresh Ubuntu 24.04 VM with /root/iris.env in place. The smallest
# single-node env file is just:
#
#   MODE=single
#   ROLE=datastore                # single node always hosts its own PG + Redis
#   NODE_ID=iris-1
#   MGMT_IP=10.0.10.11            # SSH + REST API / web UI, on the private net
#   ADMIN_NETS=10.0.10.0/24      # comma-separated; who may reach SSH and :8080
#   BOOTSTRAP_ADMIN_EMAIL=admin@example.com
#   # Secrets are generated into the env file on first run if absent:
#   #   DB_PW, IRIS_SECRET_KEY, IRIS_SESSION_SECRET, BOOTSTRAP_ADMIN_PASSWORD
#
# A cluster adds, per node (iris-vm.sh fills these in). Mgmt and cluster share
# one private network, so CLUSTER_IP equals MGMT_IP:
#
#   MODE=cluster
#   ROLE=datastore|app            # exactly one datastore node (node 1); rest app
#   CLUSTER_IP=10.0.10.11        # this node's private address (= MGMT_IP)
#   CLUSTER_NET=10.0.10.0/24     # the private subnet (Raft + shared DB ride it)
#   DB_HOST=10.0.10.11           # the datastore node's private IP (127.0.0.1 on it)
#   REDIS_HOST=10.0.10.11
#   PEERS=iris-1@http://10.0.10.11:7000,iris-2@http://10.0.10.12:7000,...
#   CLUSTER_BIND=0.0.0.0:7000
#   REDIS_PW=...                  # shared; set for cluster, empty for single
#   # Shared across EVERY node (same value), generated once by iris-vm.sh:
#   #   DB_PW, REDIS_PW, IRIS_SECRET_KEY, IRIS_SESSION_SECRET, IRIS_CLUSTER_SECRET
#
# Public MTA network (optional, single or cluster). When PUBLIC_IPS is set the
# node has a second, internet-facing interface that holds these IPs and the
# default gateway; the private interface then carries no default route and admins
# reach SSH/API over a static route. The network step applies the extra public
# IPs and that route (persisted as iris-net.service):
#
#   PUBLIC_IPS=203.0.113.10/28,203.0.113.11/28   # this node's public MTA IPs
#   PUBLIC_GW=203.0.113.1                          # default gateway (public NIC)
#   MGMT_GW=10.0.10.1                              # private gw for ADMIN_NETS route
#   PRIVATE_NET=10.0.10.0/24                       # on-link admin nets need no route
#
# Data disk. When DATA_DISK is a block device it is mounted at /var/lib/iris, and
# on the datastore node the Postgres and Valkey data directories are moved onto it
# (bind-mounted back to their usual paths). Give the datastore node the larger
# disk. DATA_DISK=none keeps everything on the system disk.
#
# Optional: IRIS_VERSION (default below) with IRIS_DEB_SHA256, DATA_DISK
# (a device, or "none" to keep /var/lib/iris on the system disk), ALLOW_INSECURE
# ("1" permits plaintext http:// peer URLs on the trusted private net; default
# "1" for cluster), DB_HOST/REDIS_HOST (default 127.0.0.1 when ROLE=datastore).
#
# Usage: install-guest.sh [step...]     (default: all steps, in order)
#
# Safe to run again: passwords, databases and the data disk are kept.
set -Eeuo pipefail

ENV_FILE=/root/iris.env
STATE_DIR=/var/lib/iris-install
ALL_STEPS=(base network disk postgres redis iris config firewall bootstrap)
CURRENT=setup

log() { printf '==> %s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

status() { # status <word> [step]: read by iris-vm.sh through the guest agent
	install -d -m 0755 "$STATE_DIR"
	printf '%s %s %s\n' "$1" "${2:--}" "$(date -u +%FT%TZ)" >"$STATE_DIR/status"
}

# put <mode> <owner:group> <path>: write stdin to a file that never exists with
# looser permissions than asked for.
put() {
	local tmp
	tmp=$(mktemp "$(dirname "$3")/.put.XXXXXX")
	cat >"$tmp"
	chown "$2" "$tmp"
	chmod "$1" "$tmp"
	mv -f "$tmp" "$3"
}

retry() { # retry <tries> <command...>: another apt or a slow mirror may be busy
	local tries=$1 i
	shift
	for ((i = 1; i <= tries; i++)); do
		"$@" && return 0
		((i == tries)) || { log "attempt $i of $tries failed; trying again"; sleep 10; }
	done
	return 1
}

apt_update() { retry 12 apt-get -q update; }
apt_install() {
	retry 3 apt-get -q -o DPkg::Lock::Timeout=600 install -y --no-install-recommends "$@"
}
installed() { [[ $(dpkg-query -W -f '${db:Status-Status}' "$1" 2>/dev/null) == installed ]]; }

# --- settings ---------------------------------------------------------------

IP_RE='([0-9]{1,3}\.){3}[0-9]{1,3}'
NETS_RE="$IP_RE/[0-9]{1,2}(,$IP_RE/[0-9]{1,2})*"
need() { # need <name> <regex> [empty-ok]
	local v=${!1:-}
	[[ -z $v && ${3:-} == empty-ok ]] && return 0
	[[ $v =~ ^($2)$ ]] || die "$ENV_FILE: $1 is missing or invalid: '$v'"
}

# iface_with <ip>: the interface that currently holds <ip> (no prefix), or empty.
iface_with() { awk -v ip="$1/" 'index($4, ip) == 1 && !f {print $2; f = 1}' <<<"$IP_ADDRS"; }

load_settings() {
	[[ -r $ENV_FILE ]] || die "$ENV_FILE not found; see the top of this script"
	chmod 0600 "$ENV_FILE"

	: "${MODE:=single}" "${ROLE:=datastore}"
	# Generate any secret that is not already present, so a hand-written env file
	# needs only the non-secret settings. In a cluster, iris-vm.sh writes the
	# SAME shared secrets into every node's file, so this branch does not fire.
	local k
	for k in DB_PW IRIS_SECRET_KEY IRIS_SESSION_SECRET BOOTSTRAP_ADMIN_PASSWORD; do
		grep -q "^$k=" "$ENV_FILE" || case $k in
		IRIS_SECRET_KEY) printf '%s=%s\n' "$k" "$(openssl rand -hex 32)" >>"$ENV_FILE" ;;
		*) printf '%s=%s\n' "$k" "$(openssl rand -hex 24)" >>"$ENV_FILE" ;;
		esac
	done
	if [[ ${MODE:-single} == cluster ]] && ! grep -q '^IRIS_CLUSTER_SECRET=' "$ENV_FILE"; then
		printf 'IRIS_CLUSTER_SECRET=%s\n' "$(openssl rand -hex 32)" >>"$ENV_FILE"
	fi
	# shellcheck disable=SC1090
	. "$ENV_FILE"

	: "${IRIS_VERSION:=0.2.1}"
	[[ ${IRIS_VERSION} == 0.2.1 && -z ${IRIS_DEB_SHA256:-} ]] &&
		IRIS_DEB_SHA256=e4eab4b80d7d169fa9497b0d8d0e93aef6696eebd0ace822838ca176f8b235ed
	: "${IRIS_DEB_SHA256:=}"
	: "${DATA_DISK:=/dev/disk/by-id/scsi-0QEMU_QEMU_HARDDISK_drive-scsi1}"
	: "${CLUSTER_IP:=}" "${CLUSTER_NET:=}" "${PEERS:=}" "${CLUSTER_BIND:=0.0.0.0:7000}"
	: "${REDIS_PW:=}" "${BOOTSTRAP_ADMIN_EMAIL:=}"
	: "${PUBLIC_IPS:=}" "${PUBLIC_GW:=}" "${MGMT_GW:=}" "${PRIVATE_NET:=}"
	[[ ${MODE} == cluster ]] && : "${ALLOW_INSECURE:=1}" || : "${ALLOW_INSECURE:=0}"
	# Where the datastore lives: this box when ROLE=datastore, else the given host.
	if [[ ${ROLE} == datastore ]]; then
		: "${DB_HOST:=127.0.0.1}" "${REDIS_HOST:=127.0.0.1}"
	else
		[[ -n ${DB_HOST:-} ]] || die "ROLE=app needs DB_HOST (the datastore node's private IP)"
		: "${REDIS_HOST:=$DB_HOST}"
	fi
	# The datastore node runs migrations and bootstraps the owner; app nodes do
	# neither (they share one database with the datastore node).
	[[ ${ROLE} == datastore ]] && MIGRATE=true || MIGRATE=false

	need MODE 'single|cluster'
	need ROLE 'datastore|app'
	need NODE_ID '[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?'
	need MGMT_IP "$IP_RE"
	need ADMIN_NETS "$NETS_RE"
	need IRIS_VERSION '[0-9]+\.[0-9]+\.[0-9]+'
	need IRIS_DEB_SHA256 '[0-9a-f]{64}' empty-ok
	need DB_PW '[A-Za-z0-9]{12,}'
	need IRIS_SECRET_KEY '[0-9a-f]{64}'
	need IRIS_SESSION_SECRET '.{16,}'
	need DB_HOST "$IP_RE"
	need REDIS_HOST "$IP_RE"
	if [[ ${MODE} == cluster ]]; then
		need CLUSTER_IP "$IP_RE"
		need CLUSTER_NET "$IP_RE/[0-9]{1,2}"
		need CLUSTER_BIND "$IP_RE:[0-9]{1,5}|[0-9]{1,5}"
		need PEERS '[a-z0-9-]+@https?://[^,]+(,[a-z0-9-]+@https?://[^,]+)*'
		need IRIS_CLUSTER_SECRET '.{32,}'
		need REDIS_PW '[A-Za-z0-9]{12,}'
	fi
	# Public MTA network (optional). When present it carries the default gateway;
	# MGMT_GW is then the next hop for the admin static route (may be empty when
	# admins live on the private subnet). PRIVATE_NET marks the on-link admin net.
	if [[ -n $PUBLIC_IPS ]]; then
		need PUBLIC_IPS "$NETS_RE"
		need PUBLIC_GW "$IP_RE"
	fi
	[[ -z $MGMT_GW ]] || need MGMT_GW "$IP_RE"
	[[ -z $PRIVATE_NET ]] || need PRIVATE_NET "$IP_RE/[0-9]{1,2}"
	[[ -z ${BOOTSTRAP_ADMIN_EMAIL} ]] || need BOOTSTRAP_ADMIN_EMAIL '[^@]+@[^@]+'

	IP_ADDRS=$(ip -o -4 addr show)
	[[ $IP_ADDRS == *" $MGMT_IP/"* ]] || die "this machine does not have MGMT_IP $MGMT_IP"
	MGMT_IF=$(iface_with "$MGMT_IP")
	if [[ ${MODE} == cluster ]]; then
		[[ $IP_ADDRS == *" $CLUSTER_IP/"* ]] || die "this machine does not have CLUSTER_IP $CLUSTER_IP"
		CLUSTER_IF=$(iface_with "$CLUSTER_IP")
	fi
	if [[ -n $PUBLIC_IPS ]]; then
		local pbase=${PUBLIC_IPS%%,*}
		pbase=${pbase%/*}
		[[ $IP_ADDRS == *" $pbase/"* ]] || die "this machine does not have the first public IP $pbase"
		PUBLIC_IF=$(iface_with "$pbase")
	fi
}

# --- steps ------------------------------------------------------------------

step_base() {
	put 0644 root:root /etc/apt/apt.conf.d/90no-recommends <<-'EOF'
		APT::Install-Recommends "false";
		APT::Install-Suggests "false";
	EOF
	apt_update
	local p keep=() drop=()
	for p in openssh-server sudo cloud-init netplan.io systemd-resolved unattended-upgrades; do
		! installed "$p" || keep+=("$p")
	done
	((${#keep[@]} == 0)) || apt-mark manual "${keep[@]}" >/dev/null
	for p in snapd lxd-installer apport pollinate; do
		! installed "$p" || drop+=("$p")
	done
	((${#drop[@]} == 0)) || apt-get -q -o DPkg::Lock::Timeout=600 purge -y "${drop[@]}"
	# The agent comes first: the Proxmox host follows the progress through it.
	apt_install qemu-guest-agent
	systemctl start qemu-guest-agent 2>/dev/null || true # needs the virtio port
	retry 3 apt-get -q -o DPkg::Lock::Timeout=600 -y upgrade
	apt_install ca-certificates curl nftables logrotate openssl python3
}

# When the node has a public interface, cloud-init set only its first IP and the
# default gateway there; add the remaining public IPs, and (since the default
# route is on the public NIC) a static route so ADMIN_NETS reach SSH/API over the
# private interface. A small oneshot service re-applies this on every boot.
step_network() {
	if [[ -z ${PUBLIC_IPS:-} ]]; then
		log "no public network: single interface, default route unchanged"
		return
	fi
	install -d -m 0755 /etc/iris
	put 0600 root:root /etc/iris/iris-net.env <<-EOF
		PUBLIC_IPS=$PUBLIC_IPS
		MGMT_IP=$MGMT_IP
		MGMT_GW=$MGMT_GW
		ADMIN_NETS=$ADMIN_NETS
		PRIVATE_NET=$PRIVATE_NET
	EOF
	put 0755 root:root /usr/local/sbin/iris-netcfg <<-'EOF'
		#!/usr/bin/env bash
		# Apply the node's extra public IPs and the admin static route. Idempotent.
		set -eu
		. /etc/iris/iris-net.env
		addrs=$(ip -o -4 addr show)
		iface_with() { awk -v ip="$1/" 'index($4, ip) == 1 && !f {print $2; f = 1}' <<<"$addrs"; }
		first=${PUBLIC_IPS%%,*}
		pubif=$(iface_with "${first%/*}")
		[[ -n $pubif ]] || { echo "iris-netcfg: no interface holds ${first%/*}" >&2; exit 1; }
		IFS=,
		for ip in $PUBLIC_IPS; do ip addr replace "$ip" dev "$pubif"; done
		unset IFS
		[[ -n ${MGMT_GW:-} ]] || exit 0
		mgmtif=$(iface_with "$MGMT_IP")
		[[ -n $mgmtif ]] || { echo "iris-netcfg: no interface holds $MGMT_IP" >&2; exit 1; }
		IFS=,
		for net in $ADMIN_NETS; do
			[[ $net == "${PRIVATE_NET:-}" ]] && continue   # on-link, no route needed
			ip route replace "$net" via "$MGMT_GW" dev "$mgmtif"
		done
		unset IFS
	EOF
	put 0644 root:root /etc/systemd/system/iris-net.service <<-'EOF'
		[Unit]
		Description=iris extra public IPs and admin static routes
		After=network-online.target
		Wants=network-online.target

		[Service]
		Type=oneshot
		RemainAfterExit=yes
		ExecStart=/usr/local/sbin/iris-netcfg

		[Install]
		WantedBy=multi-user.target
	EOF
	systemctl daemon-reload
	systemctl enable iris-net.service
	systemctl restart iris-net.service
}

# An optional second disk holds the state directory (/var/lib/iris). On the
# datastore node step_postgres and step_redis also move the Postgres and Valkey
# data directories onto it. The system disk is used when DATA_DISK=none or absent.
step_disk() {
	if [[ $DATA_DISK == none || ! -b $DATA_DISK ]]; then
		log "no data disk: state stays on the system disk"
		return
	fi
	if mountpoint -q /var/lib/iris; then
		log "/var/lib/iris is already mounted"
		return
	fi
	local label sigs parts
	label=$(blkid -p -s LABEL -o value "$DATA_DISK" || true)
	sigs=$(wipefs -n --noheadings "$DATA_DISK") || die "cannot inspect $DATA_DISK"
	parts=$(lsblk -nro NAME "$DATA_DISK" | tail -n +2)
	if [[ $label == iris-data ]]; then
		log "keeping the existing data disk"
	elif [[ -z $sigs && -z $parts ]]; then
		mkfs.ext4 -q -L iris-data "$DATA_DISK"
	else
		die "$DATA_DISK is not empty and not ours; refusing to format it"
	fi
	install -d -m 0755 /var/lib/iris
	grep -q '^LABEL=iris-data ' /etc/fstab ||
		echo 'LABEL=iris-data /var/lib/iris ext4 defaults,nosuid,nodev 0 2' >>/etc/fstab
	systemctl daemon-reload
	udevadm settle
	mount /var/lib/iris
}

# bind_to_data <dir>: move <dir> onto the data disk (/var/lib/iris/<name>) and
# bind-mount it back, so a service's data physically lives on the data disk while
# its usual path is unchanged. Survives reboots (fstab) and is idempotent. A no-op
# when there is no data disk (state then stays on the system disk). The caller
# stops the service first; <dir> must not be in use.
bind_to_data() {
	local src=$1 name target
	mountpoint -q /var/lib/iris || { log "no data disk: $src stays on the system disk"; return; }
	mountpoint -q "$src" && { log "$src is already on the data disk"; return; }
	name=$(basename "$src")
	target=/var/lib/iris/$name
	if [[ -e $target ]]; then
		rm -rf "$src" # a previous run already moved the data; drop the fresh empty dir
	else
		[[ -e $src ]] && mv "$src" "$target" || install -d "$target"
	fi
	mkdir -p "$src"
	chown --reference="$target" "$src"
	chmod --reference="$target" "$src"
	grep -qE "^[^#]*[[:space:]]${src//\//\\/}[[:space:]]" /etc/fstab ||
		echo "$target $src none bind 0 0" >>/etc/fstab
	systemctl daemon-reload
	mount "$src"
}

psql_root() { (cd / && runuser -u postgres -- psql -X -q -v ON_ERROR_STOP=1 "$@"); }

ensure_db() { # ensure_db <name> <password>
	psql_root <<-EOF
		SELECT 'CREATE ROLE $1 LOGIN' WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '$1') \gexec
		ALTER ROLE $1 LOGIN PASSWORD '$2';
		SELECT 'CREATE DATABASE $1 OWNER $1' WHERE NOT EXISTS (SELECT FROM pg_database WHERE datname = '$1') \gexec
	EOF
}

# TimescaleDB must be Timescale's own build: iris's event-log migrations create
# hypertables and retention policies that distribution builds leave out.
step_postgres() {
	[[ $ROLE == datastore ]] || { log "app node: Postgres runs on the datastore node"; return; }
	# postgresql-common creates /var/lib/postgresql and the postgres user but no
	# cluster yet; move that directory onto the data disk BEFORE postgresql-16 is
	# installed, so the cluster (and every later version) is created on it.
	apt_install postgresql-common
	bind_to_data /var/lib/postgresql
	retry 12 /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh -y
	retry 5 curl -fsSL https://packagecloud.io/timescale/timescaledb/gpgkey -o /usr/share/keyrings/timescaledb.asc
	chmod 0644 /usr/share/keyrings/timescaledb.asc
	put 0644 root:root /etc/apt/sources.list.d/timescaledb.list <<-'EOF'
		deb [signed-by=/usr/share/keyrings/timescaledb.asc] https://packagecloud.io/timescale/timescaledb/ubuntu/ noble main
	EOF
	apt_update
	apt_install postgresql-16 timescaledb-2-postgresql-16
	put 0644 root:root /etc/postgresql/16/main/conf.d/timescaledb.conf <<-'EOF'
		shared_preload_libraries = 'timescaledb'
	EOF
	# In a cluster the app nodes reach Postgres over the private network.
	if [[ $MODE == cluster ]]; then
		put 0644 postgres:postgres /etc/postgresql/16/main/conf.d/iris-listen.conf <<-EOF
			listen_addresses = 'localhost,$CLUSTER_IP'
		EOF
		# Allow the iris role from the private subnet, password-authenticated.
		local hba=/etc/postgresql/16/main/pg_hba.conf
		grep -qF "iris $CLUSTER_NET" "$hba" ||
			echo "host iris iris $CLUSTER_NET scram-sha-256" >>"$hba"
	fi
	systemctl restart postgresql@16-main
	ensure_db iris "$DB_PW"
	psql_root -d iris -c 'CREATE EXTENSION IF NOT EXISTS timescaledb' 2>/dev/null || true
}

# Valkey is a drop-in Redis; iris uses it for the mail/DSN event streams, the
# suppression cache and (in a cluster) shared egress throttles.
step_redis() {
	[[ $ROLE == datastore ]] || { log "app node: Redis runs on the datastore node"; return; }
	apt_install valkey-server
	# Keep the event-stream/suppression data on the data disk, next to Postgres.
	systemctl stop valkey-server 2>/dev/null || true
	bind_to_data /var/lib/valkey
	if [[ $MODE == cluster ]]; then
		# iris: reachable on the private network, password-protected.
		install -d -m 0755 /etc/valkey/valkey.conf.d
		put 0640 root:valkey /etc/valkey/valkey.conf.d/iris.conf <<-EOF
			bind 127.0.0.1 $CLUSTER_IP
			protected-mode no
			requirepass $REDIS_PW
		EOF
		grep -q '^include /etc/valkey/valkey.conf.d/iris.conf' /etc/valkey/valkey.conf ||
			echo 'include /etc/valkey/valkey.conf.d/iris.conf' >>/etc/valkey/valkey.conf
	fi
	systemctl enable valkey-server
	systemctl restart valkey-server
	local ping=(valkey-cli)
	[[ -n $REDIS_PW ]] && ping+=(-a "$REDIS_PW")
	retry 3 "${ping[@]}" ping >/dev/null 2>&1 || die "Valkey does not answer; see: journalctl -u valkey-server"
}

step_iris() {
	local deb=iris_${IRIS_VERSION}_amd64.deb dir
	dir=$(mktemp -d)
	chmod 0755 "$dir" # apt reads the package as its own user
	retry 5 curl -fsSL -o "$dir/$deb" \
		"https://github.com/menta2k/iris-rs/releases/download/v$IRIS_VERSION/$deb"
	if [[ -n ${IRIS_DEB_SHA256:-} ]]; then
		echo "$IRIS_DEB_SHA256  $dir/$deb" | sha256sum --check --quiet || die "$deb: wrong checksum"
	else
		log "warning: no IRIS_DEB_SHA256 set, $deb was not checked"
	fi
	systemctl stop iris 2>/dev/null || true # the package ships the service disabled
	apt_install "$dir/$deb"
	rm -rf "$dir"
}

# Render /etc/iris/iris.yaml (non-secret) and /etc/iris/iris.env (secrets +
# connections + cluster, read by the service through a drop-in). Secrets live in
# the env file, never the YAML, and the DSN password never reaches the YAML.
step_config() {
	local dsn="postgres://iris:$DB_PW@$DB_HOST:5432/iris?sslmode=disable"
	local redis_addr="$REDIS_HOST:6379"

	put 0640 root:iris /etc/iris/iris.yaml <<-EOF
		# Managed by install-guest.sh. Secrets and connection strings come from
		# /etc/iris/iris.env (environment overrides), not this file.
		server:
		  http: { addr: ":8080", timeout: 30s }
		data:
		  database:
		    dsn: "postgres://iris@localhost:5432/iris?sslmode=disable"
		    max_conns: 10
		    min_conns: 2
		    conn_max_lifetime: 1h
		    migrate_on_start: $MIGRATE
		  redis:
		    addr: "localhost:6379"
		    db: 0
		    consumer_name: "$NODE_ID"
		auth:
		  session_ttl: 12h
		  session_token_secret: ""   # via IRIS_SESSION_SECRET
		  secret_key: ""             # via IRIS_SECRET_KEY
		  mfa_required: true
		  dev_bypass: false
		kumomta:
		  base_url: "http://localhost:8000"
		  stub: true                 # control plane only, until `iris kumomta install`
		  config_path: "/opt/kumomta/etc/policy/iris_generated.lua"
		rspamd:
		  base_url: "http://localhost:11334"
		  stub: true
		log:
		  level: "info"
	EOF

	{
		printf 'IRIS_DATABASE_DSN=%s\n' "$dsn"
		printf 'IRIS_REDIS_ADDR=%s\n' "$redis_addr"
		[[ -n $REDIS_PW ]] && printf 'IRIS_REDIS_PASSWORD=%s\n' "$REDIS_PW"
		printf 'IRIS_SECRET_KEY=%s\n' "$IRIS_SECRET_KEY"
		printf 'IRIS_SESSION_SECRET=%s\n' "$IRIS_SESSION_SECRET"
		if [[ $MODE == cluster ]]; then
			printf 'IRIS_CLUSTER_ENABLED=true\n'
			printf 'IRIS_CLUSTER_NODE_ID=%s\n' "$NODE_ID"
			printf 'IRIS_CLUSTER_PEERS=%s\n' "$PEERS"
			printf 'IRIS_CLUSTER_BIND=%s\n' "$CLUSTER_BIND"
			printf 'IRIS_CLUSTER_SECRET=%s\n' "$IRIS_CLUSTER_SECRET"
			printf 'IRIS_CLUSTER_DATA_DIR=%s\n' "/var/lib/iris/cluster"
			[[ $ALLOW_INSECURE == 1 ]] && printf 'IRIS_CLUSTER_ALLOW_INSECURE=true\n'
		fi
		# Only the datastore node bootstraps the first owner (shared DB).
		if [[ $ROLE == datastore && -n $BOOTSTRAP_ADMIN_EMAIL ]]; then
			printf 'IRIS_BOOTSTRAP_ADMIN_EMAIL=%s\n' "$BOOTSTRAP_ADMIN_EMAIL"
			printf 'IRIS_BOOTSTRAP_ADMIN_PASSWORD=%s\n' "$BOOTSTRAP_ADMIN_PASSWORD"
		fi
	} | put 0640 root:iris /etc/iris/iris.env

	install -d -o iris -g iris -m 0750 /var/lib/iris
	install -d /etc/systemd/system/iris.service.d
	put 0644 root:root /etc/systemd/system/iris.service.d/10-local.conf <<-'EOF'
		[Service]
		EnvironmentFile=/etc/iris/iris.env
	EOF
	systemctl daemon-reload
}

# shellcheck disable=SC2153 # CLUSTER_NET, MGMT_IF and PUBLIC_IF are distinct settings
step_firewall() {
	local cluster='' datastore='' mta=''
	if [[ $MODE == cluster ]]; then
		# Raft RPC and kumo-proxy (5000, no login), from cluster peers on the private net only.
		cluster="iifname \"$CLUSTER_IF\" ip saddr $CLUSTER_NET tcp dport { ${CLUSTER_BIND##*:}, 5000 } accept"
		# The datastore node also exports Postgres and Redis on the private net.
		[[ $ROLE == datastore ]] &&
			datastore="iifname \"$CLUSTER_IF\" ip saddr $CLUSTER_NET tcp dport { 5432, 6379 } accept"
	fi
	# Public MTA ports on the internet-facing interface. Nothing listens until a
	# real kumod runs here (this installer ships the control plane only, stub=true).
	[[ -n ${PUBLIC_IPS:-} ]] &&
		mta="iifname \"$PUBLIC_IF\" tcp dport { 25, 465, 587 } accept"
	put 0644 root:root /etc/nftables.conf.new <<-EOF
		#!/usr/sbin/nft -f
		flush ruleset

		table inet filter {
			chain input {
				type filter hook input priority filter; policy drop;
				iifname "lo" accept
				ct state established,related accept
				ct state invalid drop
				meta l4proto { icmp, ipv6-icmp } accept

				# Admins: SSH and the iris REST API / web UI, on the private net
				iifname "$MGMT_IF" ip saddr { $ADMIN_NETS } tcp dport { 22, 8080 } accept
				$cluster
				$datastore
				$mta
			}
			chain forward {
				type filter hook forward priority filter; policy drop;
			}
		}
	EOF
	nft -c -f /etc/nftables.conf.new || die "the firewall rules are invalid; nothing was changed"
	mv -f /etc/nftables.conf.new /etc/nftables.conf
	systemctl enable nftables
	systemctl restart nftables
}

# Start iris. On the datastore node, migrations run and the owner is bootstrapped
# on the shared DB; a healthy :8080 confirms the node is up. App nodes may need a
# few restarts until the datastore node's Postgres accepts connections — the
# service retries on its own (Restart=on-failure), so this is best-effort.
step_bootstrap() {
	systemctl enable iris
	systemctl restart iris
	if [[ $ROLE == datastore ]]; then
		retry 12 curl -fsS -o /dev/null "http://$MGMT_IP:8080/health" ||
			die "iris did not become healthy; see: journalctl -u iris"
	else
		retry 6 curl -fsS -o /dev/null "http://$MGMT_IP:8080/health" 2>/dev/null ||
			log "iris is enabled; it will connect once the datastore node is reachable"
	fi
}

# --- main -------------------------------------------------------------------

main() {
	[[ $EUID -eq 0 ]] || die "run this as root"
	local os step known
	# shellcheck disable=SC1091
	os=$(. /etc/os-release && echo "$ID $VERSION_ID")
	[[ $os == "ubuntu 24.04" ]] || die "this needs Ubuntu 24.04, not $os"
	[[ $(dpkg --print-architecture) == amd64 ]] || die "this needs an amd64 machine"
	for step in "$@"; do
		known=" ${ALL_STEPS[*]} "
		[[ $known == *" $step "* ]] || die "unknown step '$step' (steps: ${ALL_STEPS[*]})"
	done

	export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a
	trap 'status failed "$CURRENT"' EXIT
	status running setup
	load_settings
	local steps=("$@")
	((${#steps[@]})) || steps=("${ALL_STEPS[@]}")
	for CURRENT in "${steps[@]}"; do
		log "step: $CURRENT"
		status running "$CURRENT"
		"step_$CURRENT"
	done
	trap - EXIT
	if (($# == 0)); then
		touch "$STATE_DIR/done"
		status "done"
	else
		status partial "${steps[-1]}"
	fi
	log "finished"
}

main "$@"
