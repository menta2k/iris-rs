#!/usr/bin/env bash
# iris VM(s) - create minimal Ubuntu 24.04 VMs on Proxmox VE that run the
# iris-rs KumoMTA control plane, as a single node or as a cluster. Run it on the
# Proxmox host, as root:
#
#   bash -c "$(curl -fsSL https://raw.githubusercontent.com/menta2k/iris-rs/HEAD/deploy/proxmox/iris-vm.sh)"
#
# or from a checkout:  deploy/proxmox/iris-vm.sh [--dry-run]
#
# The flow follows the Proxmox VE Helper-Scripts
# (https://github.com/community-scripts/ProxmoxVE, MIT), but this script stands
# alone: it loads no remote library and sends no usage statistics.
#
# Every question can be answered in advance with a variable of the same name as
# in ask_settings, e.g. MGMT_CIDR=10.0.10.11/24. With UNATTENDED=1 nothing is
# asked, and a missing required value is an error.
#
# MODE=single|cluster chooses the topology. A cluster is NODE_COUNT nodes
# (default 3): node 1 runs the shared Postgres+Redis and iris; nodes 2..N run
# iris only, pointing at node 1. All nodes form a static-membership Raft group.
#
# Disks. Each node has a system disk (SYSTEM_GB) and an optional data disk. The
# data disk is mounted at /var/lib/iris and, on the datastore node, also holds
# the Postgres and Valkey data directories (bind-mounted), so the datastore node
# gets a larger one: DB_DATA_GB for the datastore node (node 1, or the single
# node), DATA_GB for each app node (0 = none, keep state on the system disk).
#
# Networks. One PRIVATE network (MGMT_*) always carries SSH, the web UI/API and,
# in a cluster, node-to-node Raft plus the shared Postgres/Redis on node 1.
# Optionally (PUBLIC_NET=yes) each node also gets a PUBLIC interface (PUBLIC_*)
# that holds its public MTA IP addresses AND the default gateway; the private
# interface then carries no default route, and admins reach SSH/API over a static
# route to ADMIN_NETS via MGMT_GW. Without a public network the private interface
# holds the default gateway (MGMT_GW). Per-node public IPs are given as
# PUBLIC_IPS_1, PUBLIC_IPS_2, … (comma-separated CIDRs each).
#
# IRIS_REF selects the branch/tag install-guest.sh is downloaded from; IRIS_VERSION
# selects the released .deb the guest installs.
set -Eeuo pipefail

BACKTITLE="iris-rs - Proxmox VE"
RAW_URL="https://raw.githubusercontent.com/menta2k/iris-rs/${IRIS_REF:-HEAD}/deploy/proxmox"
IMG="ubuntu-24.04-minimal-cloudimg-amd64.img"
IMG_URL="https://cloud-images.ubuntu.com/minimal/releases/noble/release"
CACHE_DIR="/var/lib/vz/template/cache"
DEFAULT_IRIS_VERSION="0.2.1"
DRY_RUN=no
WORK=
CREATED_VMIDS=()

# --- output -----------------------------------------------------------------

if [[ -t 1 ]]; then
	RD=$'\033[01;31m' GN=$'\033[1;92m' YW=$'\033[33m' BL=$'\033[36m' CL=$'\033[m'
else
	RD='' GN='' YW='' BL='' CL=''
fi
msg_info() { printf ' %s…%s %s\n' "$YW" "$CL" "$1"; }
msg_ok() { printf ' %s✔%s %s\n' "$GN" "$CL" "$1"; }
msg_warn() { printf ' %s!%s %s\n' "$YW" "$CL" "$1"; }
die() { printf ' %s✖%s %s\n' "$RD" "$CL" "$1" >&2; exit 1; }

cleanup() {
	local rc=$? id
	[[ -z $WORK ]] || rm -rf "$WORK"
	# Only ever remove VMs this run created, and only before their first start
	# (create_vm clears the entry once a VM is started and therefore kept).
	if ((rc != 0)) && ((${#CREATED_VMIDS[@]})); then
		for id in "${CREATED_VMIDS[@]}"; do
			msg_warn "removing the unfinished VM $id"
			qm destroy "$id" --purge >/dev/null 2>&1 || msg_warn "could not remove VM $id"
		done
	fi
	exit "$rc"
}

run() { # run <command...>: or only print it, with --dry-run
	if [[ $DRY_RUN == yes ]]; then
		printf ' %s+%s' "$BL" "$CL"
		printf ' %q' "$@"
		printf '\n'
	else
		"$@" >/dev/null
	fi
}

# --- questions --------------------------------------------------------------

IP_RE='((25[0-5]|2[0-4][0-9]|1?[0-9]?[0-9])\.){3}(25[0-5]|2[0-4][0-9]|1?[0-9]?[0-9])'
CIDR_RE="$IP_RE/([1-9]|[12][0-9]|3[0-2])"
NETS_RE="$CIDR_RE(,$CIDR_RE)*"
VLAN_RE='([1-9][0-9]{0,2}|[1-3][0-9]{3}|40[0-8][0-9]|409[0-4])'

# ask <variable> <question> <default> <regex, or - for free text> [optional]
ask() {
	local var=$1 question=$2 default=$3 re=$4 optional=${5:-} value preset=no
	[[ -z ${!var+x} ]] || preset=yes
	value=${!var-$default}
	while :; do
		if [[ ${UNATTENDED:-0} != 1 && $preset == no ]]; then
			value=$(whiptail --backtitle "$BACKTITLE" --title "IRIS VM" \
				--inputbox "\n$question" 12 74 "$value" 3>&1 1>&2 2>&3) || die "cancelled"
		fi
		value=${value//[[:space:]]/}
		if [[ -z $value && -n $optional ]] || [[ -n $value && $value =~ ^($re)$ ]]; then
			printf -v "$var" '%s' "$value"
			return
		fi
		[[ ${UNATTENDED:-0} != 1 && $preset == no ]] || die "$var: invalid or missing value '$value'"
		whiptail --backtitle "$BACKTITLE" --title "INVALID VALUE" \
			--msgbox "'$value' is not valid here." 8 58
	done
}

yesno() { # yesno <title> <text> [extra whiptail options]: yes when unattended
	[[ ${UNATTENDED:-0} != 1 ]] || return 0
	whiptail --backtitle "$BACKTITLE" --title "$1" "${@:3}" --yesno "$2" 20 74
}

ip2int() { local IFS=. a b c d; read -r a b c d <<<"$1"; echo $(((10#$a << 24) + (10#$b << 16) + (10#$c << 8) + 10#$d)); }
int2ip() { printf '%d.%d.%d.%d\n' $(($1 >> 24 & 255)) $(($1 >> 16 & 255)) $(($1 >> 8 & 255)) $(($1 & 255)); }
network_of() { # network_of 10.0.14.3/24 -> 10.0.14.0/24
	local bits=${1#*/} n
	n=$(($(ip2int "${1%/*}") & (0xffffffff << (32 - bits)) & 0xffffffff))
	printf '%s/%s\n' "$(int2ip "$n")" "$bits"
}
in_network() { [[ $(network_of "$1/${2#*/}") == $(network_of "$2") ]]; } # in_network <ip> <cidr>
# nth_cidr <base-cidr> <offset> -> the CIDR <offset> addresses above the base.
nth_cidr() { printf '%s/%s\n' "$(int2ip $(($(ip2int "${1%/*}") + $2)))" "${1#*/}"; }

pick_storage() {
	[[ -z ${STORAGE:-} ]] || return 0
	local menu=() name type free count=0
	while read -r name type free; do
		menu+=("$name" "$type, $((free / 1024 / 1024)) GB free")
		count=$((count + 1))
	done < <(pvesm status --content images --enabled 1 | awk 'NR > 1 && $3 == "active" {print $1, $2, $6}')
	((count > 0)) || die "no storage on this host can hold VM disks"
	if ((count == 1)) || [[ ${UNATTENDED:-0} == 1 ]]; then
		STORAGE=${menu[0]}
		return
	fi
	STORAGE=$(whiptail --backtitle "$BACKTITLE" --title "STORAGE" --menu \
		"\nWhere should the VM disks go?" 18 70 8 "${menu[@]}" 3>&1 1>&2 2>&3) || die "cancelled"
}

ask_settings() {
	pick_storage
	ask MODE "Topology: 'single' (one all-in-one node) or 'cluster' (N nodes,\nshared Postgres+Redis on node 1):" single '(single|cluster)'
	[[ $MODE == cluster ]] && ask NODE_COUNT "How many nodes? (3 or 5 recommended for quorum):" 3 '[1-9]' || NODE_COUNT=1

	# Private network: SSH, web UI/API, and in a cluster Raft + the shared DB.
	ask MGMT_BRIDGE "Bridge for the PRIVATE network (SSH, web UI/API, and in a cluster\nnode-to-node Raft + the shared Postgres/Redis on node 1):" vmbr0 '[A-Za-z][A-Za-z0-9_.-]{0,14}'
	ask MGMT_VLAN "VLAN tag of the private network (empty = untagged):" "" "$VLAN_RE" optional
	ask MGMT_CIDR "Private address of the FIRST node, e.g. 10.0.10.11/24.\nFurther nodes get the next addresses (.12, .13, …):" "" "$CIDR_RE"
	ask DNS "DNS server:" 1.1.1.1 "$IP_RE"
	ask ADMIN_NETS "Networks that may reach SSH and the web UI/API. Make sure your own\ncomputer is included:" "$(network_of "$MGMT_CIDR")" "$NETS_RE"

	# Optional public MTA network. It carries the public mail IPs and the default
	# gateway; the private interface then holds no default route.
	ask PUBLIC_NET "Give each node a PUBLIC interface for MTA traffic? It holds the\npublic mail IPs AND the default gateway (yes/no):" no '(yes|no)'
	if [[ $PUBLIC_NET == yes ]]; then
		ask PUBLIC_BRIDGE "Bridge for the PUBLIC (internet-facing) network:" vmbr0 '[A-Za-z][A-Za-z0-9_.-]{0,14}'
		ask PUBLIC_VLAN "VLAN tag of the public network (empty = untagged):" "" "$VLAN_RE" optional
		ask PUBLIC_GW "Default gateway on the public network:" "" "$IP_RE"
		ask MGMT_GW "Gateway on the private network, for a static route so ADMIN_NETS\ncan reach SSH/API (empty = admins are on the private subnet):" "" "$IP_RE" optional
		local i
		for ((i = 1; i <= NODE_COUNT; i++)); do
			ask "PUBLIC_IPS_$i" "Public MTA IP(s) for node $i, comma-separated CIDRs, e.g.\n203.0.113.$((9 + i))/28 or 203.0.113.$((9 + i))/28,203.0.113.$((20 + i))/28:" "" "$NETS_RE"
		done
	else
		ask MGMT_GW "Gateway of the private network (the default route):" "" "$IP_RE"
	fi

	ask SSH_KEY_FILE "File on this host with your SSH PUBLIC key:" /root/.ssh/authorized_keys '/[A-Za-z0-9_./@-]+'
	ask ADMIN_EMAIL "Login email for the first iris owner (bootstrapped on node 1):" admin@example.com '[^@[:space:]]+@[^@[:space:]]+'

	if [[ ${ADVANCED:-no} == yes ]]; then
		ask VMID "VM ID of the first node (further nodes get the next IDs):" "$(pvesh get /cluster/nextid)" '[1-9][0-9]{2,8}'
		ask VM_NAME "VM name prefix:" iris '[a-z0-9]([a-z0-9-]{0,40}[a-z0-9])?'
		ask VM_USER "Login user:" ops '[a-z][a-z0-9_-]{0,30}'
		ask CORES "CPU cores per node:" 2 '[1-9][0-9]{0,2}'
		ask MEMORY "Memory per node in MB (at least 2048):" 4096 '20[4-9][0-9]|2[1-9][0-9]{2}|[3-9][0-9]{3}|[1-9][0-9]{4,6}'
		ask SYSTEM_GB "System disk in GB (at least 10):" 20 '[1-9][0-9]{1,4}'
		ask DB_DATA_GB "Data disk in GB on the datastore node (holds Postgres, Valkey\nand iris state; 0 = none, keep on the system disk):" 80 '[0-9]{1,5}'
		[[ $MODE == cluster ]] &&
			ask DATA_GB "Data disk in GB on each APP node (iris state only; 0 = none):" 20 '[0-9]{1,5}' || DATA_GB=0
		ask IRIS_VERSION "iris release to install (the .deb version):" "$DEFAULT_IRIS_VERSION" '[0-9]+\.[0-9]+\.[0-9]+'
	else
		: "${VMID:=$(pvesh get /cluster/nextid)}" "${VM_NAME:=iris}" "${VM_USER:=ops}" "${CORES:=2}"
		: "${MEMORY:=4096}" "${SYSTEM_GB:=20}" "${DB_DATA_GB:=80}" "${IRIS_VERSION:=$DEFAULT_IRIS_VERSION}"
		[[ $MODE == cluster ]] && : "${DATA_GB:=20}" || DATA_GB=0
	fi
}

check_settings() {
	[[ $NODE_COUNT -ge 1 ]] || die "NODE_COUNT must be at least 1"
	: "${PUBLIC_NET:=no}"
	PRIVATE_NET=$(network_of "$MGMT_CIDR")
	local net list=
	for net in ${ADMIN_NETS//,/ }; do list+="${list:+,}$(network_of "$net")"; done
	ADMIN_NETS=$list

	if [[ $PUBLIC_NET == yes ]]; then
		[[ -d /sys/class/net/$PUBLIC_BRIDGE ]] || die "bridge $PUBLIC_BRIDGE does not exist on this host"
		# The default route lives on the public net; the private net optionally gets
		# a static route to ADMIN_NETS via MGMT_GW.
		[[ -z ${MGMT_GW:-} ]] || in_network "$MGMT_GW" "$MGMT_CIDR" ||
			die "MGMT_GW $MGMT_GW is not in $PRIVATE_NET"
	else
		[[ -n ${MGMT_GW:-} ]] || die "MGMT_GW is required without a public network (it is the default route)"
		in_network "$MGMT_GW" "$MGMT_CIDR" || die "gateway $MGMT_GW is not in $PRIVATE_NET"
	fi

	if [[ $MODE == cluster ]]; then
		((NODE_COUNT % 2 == 1)) || msg_warn "an even node count ($NODE_COUNT) gives no clean quorum; 3 or 5 is better"
	fi
	[[ $VMID =~ ^[1-9][0-9]{2,8}$ ]] || die "invalid VM ID '$VMID'"
	local i id
	for ((i = 0; i < NODE_COUNT; i++)); do
		id=$((VMID + i))
		! qm status "$id" >/dev/null 2>&1 || die "VM $id already exists"
	done
	[[ -r $SSH_KEY_FILE ]] || die "cannot read $SSH_KEY_FILE"
	! grep -q 'PRIVATE KEY' "$SSH_KEY_FILE" || die "$SSH_KEY_FILE is a PRIVATE key; use the .pub file"
	ssh-keygen -l -f "$SSH_KEY_FILE" >/dev/null 2>&1 || die "$SSH_KEY_FILE holds no SSH public key"
	[[ -d /sys/class/net/$MGMT_BRIDGE ]] || die "bridge $MGMT_BRIDGE does not exist on this host"

	# Shared secrets, generated once and injected into every node.
	DB_PW=$(openssl rand -hex 24)
	REDIS_PW=$(openssl rand -hex 24)
	IRIS_SECRET_KEY=$(openssl rand -hex 32)       # 64 hex chars = AES-256 key
	IRIS_SESSION_SECRET=$(openssl rand -hex 32)
	IRIS_CLUSTER_SECRET=$(openssl rand -hex 32)   # >= 32 chars
	ADMIN_PW=$(openssl rand -base64 18 | tr -dc 'A-Za-z0-9' | head -c 24)

	# Precompute per-node private addresses, the peer list and the public IPs.
	# Cluster peers and the shared DB ride the private network.
	PEERS=
	for ((i = 0; i < NODE_COUNT; i++)); do
		NODE_MGMT[i]=$(nth_cidr "$MGMT_CIDR" "$i")
		[[ $MODE == cluster ]] && PEERS+="${PEERS:+,}iris-$((i + 1))@http://${NODE_MGMT[i]%/*}:7000"
		if [[ $PUBLIC_NET == yes ]]; then
			local var="PUBLIC_IPS_$((i + 1))"
			[[ -n ${!var:-} ]] || die "$var is required (public IPs for node $((i + 1)))"
			NODE_PUBLIC[i]=${!var}
			in_network "$PUBLIC_GW" "${NODE_PUBLIC[0]%%,*}" ||
				die "PUBLIC_GW $PUBLIC_GW is not in $(network_of "${NODE_PUBLIC[0]%%,*}")"
		fi
	done
	DS_IP=$([[ $MODE == cluster ]] && echo "${NODE_MGMT[0]%/*}" || echo "")
}

summary() {
	local i topo="single node"
	[[ $MODE == cluster ]] && topo="$NODE_COUNT-node cluster (node 1 hosts Postgres+Redis)"
	local disks="datastore node +$DB_DATA_GB GB"
	[[ $MODE == cluster ]] && disks+=", app nodes +$DATA_GB GB"
	cat <<-EOF
		Topology:     $topo
		Hardware:     $CORES cores, $MEMORY MB per node
		Disks:        $SYSTEM_GB GB system + data ($disks; 0 = none)
		Storage:      $STORAGE
		Private net:  $MGMT_BRIDGE${MGMT_VLAN:+ (VLAN $MGMT_VLAN)}  ($PRIVATE_NET)$([[ $PUBLIC_NET == yes ]] && echo "" || echo "  default gw $MGMT_GW")
	EOF
	[[ $PUBLIC_NET == yes ]] &&
		printf '\t\tPublic net:   %s%s  default gw %s%s\n' "$PUBLIC_BRIDGE" "${PUBLIC_VLAN:+ (VLAN $PUBLIC_VLAN)}" \
			"$PUBLIC_GW" "${MGMT_GW:+  (admin route via $MGMT_GW)}"
	for ((i = 0; i < NODE_COUNT; i++)); do
		printf '\t\t  VM %s  iris-%s  priv %s%s%s\n' "$((VMID + i))" "$((i + 1))" "${NODE_MGMT[i]}" \
			"$([[ $PUBLIC_NET == yes ]] && echo "  pub ${NODE_PUBLIC[i]}")" \
			"$([[ $MODE == cluster ]] && echo "  ($([[ $i -eq 0 ]] && echo datastore+app || echo app))")"
	done
	printf '\t\tAdmins:       %s\n\t\tLogin:        %s, keys from %s\n\t\tFirst owner:  %s\n' \
		"$ADMIN_NETS" "$VM_USER" "$SSH_KEY_FILE" "$ADMIN_EMAIL"
}

# --- snippets storage: cloud-init reads the installer from there -------------

pick_snippet_storage() {
	SNIPPETS=$(pvesm status --content snippets --enabled 1 2>/dev/null | awk 'NR > 1 && $3 == "active" {print $1; exit}')
	[[ -z $SNIPPETS ]] || return 0
	local content
	content=$(pvesh get /storage/local --output-format json | python3 -I -c 'import json, sys; print(json.load(sys.stdin)["content"])') ||
		die "no storage for snippets; add the content type 'Snippets' to one (Datacenter > Storage)"
	yesno "SNIPPETS" "\nThe installer reaches each VM through a cloud-init snippet, but no storage\non this host accepts snippets.\n\nAdd the content type 'Snippets' to the storage 'local'?\nIts other settings stay as they are." ||
		die "cancelled"
	run pvesm set local --content "$content,snippets"
	SNIPPETS=local
}

# --- the VMs ----------------------------------------------------------------

fetch_image() {
	mkdir -p "$CACHE_DIR"
	local sum
	sum=$(curl -fsSL "$IMG_URL/SHA256SUMS" | awk -v f="*$IMG" '$2 == f {print $1}')
	[[ $sum =~ ^[0-9a-f]{64}$ ]] || die "no checksum found for $IMG"
	if ! echo "$sum  $CACHE_DIR/$IMG" | sha256sum --check --status 2>/dev/null; then
		msg_info "Downloading the Ubuntu 24.04 minimal image"
		curl -fL --progress-bar -o "$CACHE_DIR/$IMG.part" "$IMG_URL/$IMG"
		echo "$sum  $CACHE_DIR/$IMG.part" | sha256sum --check --status || die "$IMG: wrong checksum"
		mv -f "$CACHE_DIR/$IMG.part" "$CACHE_DIR/$IMG"
	fi
	msg_ok "Image ready, checksum verified"
}

guest_script() { # next to this script in a checkout, otherwise from GitHub
	local here=
	[[ ! -f ${BASH_SOURCE[0]:-} ]] || here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
	if [[ -n $here && -f $here/install-guest.sh ]]; then
		cp "$here/install-guest.sh" "$WORK/install-guest.sh"
	else
		curl -fsSL -o "$WORK/install-guest.sh" "$RAW_URL/install-guest.sh"
	fi
	bash -n "$WORK/install-guest.sh" || die "install-guest.sh is damaged"
}

# write_env <index> <file>: the guest env file for node <index> (0-based).
write_env() {
	local i=$1 out=$2 role mgmt_ip data_gb
	[[ $i -eq 0 ]] && role=datastore || role=app
	[[ $i -eq 0 ]] && data_gb=$DB_DATA_GB || data_gb=$DATA_GB
	mgmt_ip=${NODE_MGMT[i]%/*}
	{
		printf 'MODE=%s\nROLE=%s\nNODE_ID=iris-%s\n' "$MODE" "$role" "$((i + 1))"
		printf 'MGMT_IP=%s\nADMIN_NETS=%s\nPRIVATE_NET=%s\n' "$mgmt_ip" "$ADMIN_NETS" "$PRIVATE_NET"
		[[ -n ${MGMT_GW:-} ]] && printf 'MGMT_GW=%s\n' "$MGMT_GW"
		printf 'IRIS_VERSION=%s\n' "$IRIS_VERSION"
		printf 'DB_PW=%s\nIRIS_SECRET_KEY=%s\nIRIS_SESSION_SECRET=%s\n' "$DB_PW" "$IRIS_SECRET_KEY" "$IRIS_SESSION_SECRET"
		[[ $data_gb -gt 0 ]] || printf 'DATA_DISK=none\n'
		# The public interface carries this node's MTA IPs and the default gateway.
		if [[ $PUBLIC_NET == yes ]]; then
			printf 'PUBLIC_IPS=%s\nPUBLIC_GW=%s\n' "${NODE_PUBLIC[i]}" "$PUBLIC_GW"
		fi
		# Cluster peers and the shared DB ride the private network, so the cluster
		# address IS this node's private address.
		if [[ $MODE == cluster ]]; then
			printf 'CLUSTER_IP=%s\nCLUSTER_NET=%s\n' "$mgmt_ip" "$PRIVATE_NET"
			printf 'CLUSTER_BIND=0.0.0.0:7000\nALLOW_INSECURE=1\n'
			printf 'PEERS=%s\n' "$PEERS"
			printf 'IRIS_CLUSTER_SECRET=%s\nREDIS_PW=%s\n' "$IRIS_CLUSTER_SECRET" "$REDIS_PW"
			printf 'DB_HOST=%s\nREDIS_HOST=%s\n' "$DS_IP" "$DS_IP"
		fi
		# Only node 1 bootstraps the first owner (shared DB).
		if [[ $i -eq 0 ]]; then
			printf 'BOOTSTRAP_ADMIN_EMAIL=%s\nBOOTSTRAP_ADMIN_PASSWORD=%s\n' "$ADMIN_EMAIL" "$ADMIN_PW"
		fi
	} >"$out"
}

# Vendor data is merged with the user, key and network data Proxmox generates.
write_snippet() { # write_snippet <index> <file>
	write_env "$1" "$WORK/iris-$1.env"
	cat >"$WORK/iris-install.service" <<-'EOF'
		[Unit]
		Description=Install the iris-rs control plane
		After=network-online.target cloud-config.service
		Wants=network-online.target
		ConditionPathExists=!/var/lib/iris-install/done

		[Service]
		Type=oneshot
		ExecStart=/usr/local/sbin/iris-install
		StandardOutput=append:/var/log/iris-install.log
		StandardError=inherit
		TimeoutStartSec=infinity

		[Install]
		WantedBy=multi-user.target
	EOF
	cat >"$2" <<-EOF
		#cloud-config
		write_files:
		  - path: /root/iris.env
		    permissions: "0600"
		    encoding: b64
		    content: $(base64 -w0 "$WORK/iris-$1.env")
		  - path: /usr/local/sbin/iris-install
		    permissions: "0755"
		    encoding: gz+b64
		    content: $(gzip -9c "$WORK/install-guest.sh" | base64 -w0)
		  - path: /etc/systemd/system/iris-install.service
		    permissions: "0644"
		    encoding: b64
		    content: $(base64 -w0 "$WORK/iris-install.service")
		runcmd:
		  - [systemctl, daemon-reload]
		  - [systemctl, enable, iris-install.service]
		  - [systemctl, start, --no-block, iris-install.service]
	EOF
}

create_vm() { # create_vm <index>
	local i=$1 id=$((VMID + $1)) name="$VM_NAME-$(($1 + 1))"
	local vol="$SNIPPETS:snippets/iris-$id.yaml" path
	path=$(pvesm path "$vol")
	if [[ $DRY_RUN == yes ]]; then
		write_snippet "$i" "$WORK/snippet-$i.yaml"
		msg_info "would write $path ($(wc -c <"$WORK/snippet-$i.yaml") bytes)"
	else
		mkdir -p "$(dirname "$path")"
		write_snippet "$i" "$path"
	fi

	# With a public network it is net0 and holds the default gateway; the private
	# network is net1 and has no default route. Without one, the private network is
	# net0 and holds the default gateway.
	local netopts ipopts
	if [[ $PUBLIC_NET == yes ]]; then
		netopts=(--net0 "virtio,bridge=$PUBLIC_BRIDGE${PUBLIC_VLAN:+,tag=$PUBLIC_VLAN},firewall=0")
		ipopts=(--ipconfig0 "ip=${NODE_PUBLIC[i]%%,*},gw=$PUBLIC_GW")
		netopts+=(--net1 "virtio,bridge=$MGMT_BRIDGE${MGMT_VLAN:+,tag=$MGMT_VLAN},firewall=0")
		ipopts+=(--ipconfig1 "ip=${NODE_MGMT[i]}")
	else
		netopts=(--net0 "virtio,bridge=$MGMT_BRIDGE${MGMT_VLAN:+,tag=$MGMT_VLAN},firewall=0")
		ipopts=(--ipconfig0 "ip=${NODE_MGMT[i]},gw=$MGMT_GW")
	fi

	run qm create "$id" --name "$name" --ostype l26 --cpu host --cores "$CORES" --memory "$MEMORY" \
		--scsihw virtio-scsi-single --agent enabled=1 --onboot 1 --tags iris \
		--serial0 socket --vga serial0 "${netopts[@]}"
	[[ $DRY_RUN == yes ]] || CREATED_VMIDS+=("$id")
	run qm set "$id" --scsi0 "$STORAGE:0,import-from=$CACHE_DIR/$IMG,discard=on,iothread=1"
	run qm disk resize "$id" scsi0 "${SYSTEM_GB}G"
	# The datastore node (index 0) carries Postgres + Valkey, so it gets more.
	local data_gb
	[[ $i -eq 0 ]] && data_gb=$DB_DATA_GB || data_gb=$DATA_GB
	[[ $data_gb -gt 0 ]] && run qm set "$id" --scsi1 "$STORAGE:$data_gb,discard=on,iothread=1"
	run qm set "$id" --ide2 "$STORAGE:cloudinit" --boot order=scsi0 \
		--ciuser "$VM_USER" --sshkeys "$SSH_KEY_FILE" --ciupgrade 0 --nameserver "$DNS" \
		"${ipopts[@]}" --cicustom "vendor=$vol"
	msg_ok "Created VM $id ($name)"
	run qm start "$id"
	# Started, so kept from here on: drop it from the rollback set.
	if [[ $DRY_RUN == no ]]; then
		local keep=() x
		for x in "${CREATED_VMIDS[@]}"; do [[ $x == "$id" ]] || keep+=("$x"); done
		CREATED_VMIDS=("${keep[@]}")
	fi
	msg_ok "Started VM $id"
}

guest_status() { # guest_status <vmid>: the first two words of the guest status file
	qm guest exec "$1" -- cat /var/lib/iris-install/status 2>/dev/null |
		python3 -I -c 'import json, sys; print(*json.load(sys.stdin).get("out-data", "").split()[:2])' 2>/dev/null || true
}

wait_for_install() { # wait_for_install <vmid> <label>
	msg_info "Installing on $2 (VM $1); this takes about 5 to 15 minutes"
	local now last='' deadline=$((SECONDS + 3600))
	while ((SECONDS < deadline)); do
		now=$(guest_status "$1")
		if [[ -n $now && $now != "$last" ]]; then
			case $now in
			done*) msg_ok "$2 finished"; return 0 ;;
			failed*) return 1 ;;
			*) msg_info "$2: ${now#* }" ;;
			esac
			last=$now
		fi
		sleep 5
	done
	return 1
}

drop_snippet() { # drop_snippet <vmid>: the VM no longer needs the host-only file
	qm set "$1" --delete cicustom >/dev/null 2>&1 &&
		rm -f "$(pvesm path "$SNIPPETS:snippets/iris-$1.yaml")" 2>/dev/null || true
}

finish() {
	local i mgmt1=${NODE_MGMT[0]%/*}
	cat <<-EOF

		 ${GN}iris-rs is ready.${CL}

		 Web UI / API:  ${BL}http://$mgmt1:8080${CL}
		 First owner:   ${BL}$ADMIN_EMAIL${CL}
		 Password:      ${BL}ssh $VM_USER@$mgmt1 sudo grep BOOTSTRAP_ADMIN_PASSWORD /root/iris.env${CL}
	EOF
	if [[ $MODE == cluster ]]; then
		printf '\n Nodes:\n'
		for ((i = 0; i < NODE_COUNT; i++)); do
			printf '   iris-%s  %s%s  %s\n' "$((i + 1))" "${NODE_MGMT[i]%/*}" \
				"$([[ $PUBLIC_NET == yes ]] && echo "  pub ${NODE_PUBLIC[i]}")" \
				"$([[ $i -eq 0 ]] && echo "(datastore + app)" || echo "(app)")"
		done
		printf '\n Cluster health is on the web UI; or per node: %sssh %s@<node> systemctl status iris%s\n' \
			"$BL" "$VM_USER" "$CL"
	fi
	if [[ $PUBLIC_NET == yes ]]; then
		printf '\n The public MTA IPs and the admin static route are applied by iris-net.service\n'
		printf ' in each VM (see /etc/iris/iris-net.env). The default route is on the public NIC.\n'
	fi
	printf '\n The shared secrets live only in each VM at /root/iris.env (0600).\n'
	printf ' To send mail, install the package kumomta, then run: sudo iris kumomta install\n'
}

# --- main -------------------------------------------------------------------

declare -a NODE_MGMT NODE_PUBLIC

preflight() {
	[[ $EUID -eq 0 ]] || die "run this as root on the Proxmox host"
	local c
	for c in qm pvesm pvesh pveversion curl python3 whiptail ssh-keygen openssl; do
		command -v "$c" >/dev/null || die "'$c' not found: this must run on a Proxmox VE host"
	done
	local major
	major=$(pveversion | sed -nE 's#^pve-manager/([0-9]+)\..*#\1#p')
	((${major:-0} >= 8)) || die "this needs Proxmox VE 8 or newer"
	[[ $(dpkg --print-architecture) == amd64 ]] || die "this needs an amd64 host"
	[[ ${UNATTENDED:-0} == 1 || -t 0 ]] || die "no terminal; set UNATTENDED=1 and the variables"
}

main() {
	case ${1:-} in
	--dry-run) DRY_RUN=yes ;;
	-h | --help) awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "${BASH_SOURCE[0]}"; exit 0 ;;
	'') ;;
	*) die "unknown option '$1'" ;;
	esac
	trap cleanup EXIT
	preflight
	WORK=$(mktemp -d)

	yesno "IRIS VM" "\nThis creates Ubuntu 24.04 VM(s) running the iris-rs KumoMTA control\nplane: the REST API / web UI, Postgres/TimescaleDB and Redis.\n\nA cluster adds a private network between the nodes for Raft and for the\nshared database on node 1. A public interface per node is optional.\n\nContinue?" || die "cancelled"
	if [[ -z ${ADVANCED:-} && ${UNATTENDED:-0} != 1 ]]; then
		yesno "SETTINGS" "\nUse default hardware settings?\n\n2 cores, 4 GB memory, 20 GB system + 80 GB data disk, iris $DEFAULT_IRIS_VERSION.\nYou choose topology and networks in either case." \
			--yes-button Default --no-button Advanced && ADVANCED=no || ADVANCED=yes
	fi
	ask_settings
	check_settings
	yesno "READY" "\n$(summary)\n\nCreate $([[ $NODE_COUNT -gt 1 ]] && echo "these $NODE_COUNT VMs" || echo "this VM")?" || die "cancelled"

	pick_snippet_storage
	guest_script
	[[ $DRY_RUN == yes ]] || fetch_image

	# Node 1 first: it must host Postgres+Redis before the app nodes come up.
	create_vm 0
	if [[ $DRY_RUN == no ]]; then
		wait_for_install "$VMID" "iris-1" || {
			msg_warn "iris-1 did not finish: $(guest_status "$VMID")"
			msg_warn "Log:       ssh $VM_USER@${NODE_MGMT[0]%/*} sudo tail -n 50 /var/log/iris-install.log"
			msg_warn "Try again: ssh $VM_USER@${NODE_MGMT[0]%/*} sudo systemctl restart iris-install"
			exit 1
		}
		drop_snippet "$VMID"
	fi

	local i id ok=1
	for ((i = 1; i < NODE_COUNT; i++)); do create_vm "$i"; done
	if [[ $DRY_RUN == no ]]; then
		for ((i = 1; i < NODE_COUNT; i++)); do
			id=$((VMID + i))
			if wait_for_install "$id" "iris-$((i + 1))"; then
				drop_snippet "$id"
			else
				ok=0
				msg_warn "iris-$((i + 1)) did not finish: $(guest_status "$id")"
				msg_warn "Log: ssh $VM_USER@${NODE_MGMT[i]%/*} sudo tail -n 50 /var/log/iris-install.log"
			fi
		done
	fi

	[[ $DRY_RUN == no ]] || return 0
	((ok)) || exit 1
	finish
}

main "$@"
