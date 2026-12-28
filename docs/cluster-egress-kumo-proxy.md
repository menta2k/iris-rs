# Sending from the addresses of other nodes: kumo-proxy

A sending address (VMTA) belongs to one node, its **Owner node**. The other nodes send from
it through the **kumo-proxy** of that node, so every node can send from every address:

```
n1 (kumod) ── SOCKS5, private network ──► n2 (kumo-proxy :5000) ── from 203.0.113.12 ──► internet
```

The generated policy follows from two settings:

| Setting | Where |
|---|---|
| Owner node of the VMTA | Outbound → VMTAs |
| Proxy endpoint of each node (`IP:port`) | Operations → Cluster Health, or `iris proxy install` |

Without the endpoint, or without a running proxy, mail from the address fails on all nodes
but its owner. If a node is off, nobody can send from its addresses until it is back.

## Set up the proxy

KumoMTA's package contains the program, but no service for it. Run this on **every node that
owns an address**, after Iris has started there once:

```sh
sudo iris proxy install
```

It

1. writes and starts the systemd service `iris-kumo-proxy`, which runs as the user `kumod`;
2. checks that the proxy answers;
3. registers its address in the cluster. The other nodes use it within seconds, without
   **Apply**;
4. checks every address of this node, and shows what the firewall has to allow.

Running it again changes nothing if all is well. After an update of Iris it brings the
service up to date.

| Option | |
|---|---|
| `--dry-run` | only shows what would be done |
| `--listen IP:PORT` | where to listen. Default: the registered endpoint, or port 5000 of the private address. Needed if the host has several of them |
| `--allow-public` | allows a public address |
| `--no-register` | only sets up the service, for a host with KumoMTA's package but without Iris. Enter its address in the VMTAs or under Cluster Health |
| `--config`, `--env-file` | default `/etc/iris/iris.yaml` and `/etc/iris/iris.env` |

`sudo iris proxy status` shows whether the service, the registered endpoint and each address are
fine; the exit code is 1 if not. `sudo iris proxy uninstall` removes the service. The endpoint
stays registered: give the VMTAs another owner, or clear it under Cluster Health.

A service that was not written by Iris, such as `kumoproxy.service`, is never changed. Keep
it, and only enter its address under Cluster Health.

> **Firewall.** The proxy has no login: whoever reaches its port can send from the addresses
> of the host. Allow only the other nodes. kumo-proxy can ask for a login if it is set up with
> a policy of its own, but the policy that Iris generates has no credentials for it.

> A node from the Proxmox installer before v0.7.1 lets nobody reach the proxy; the others see
> "no answer". On each node with a proxy:
>
> ```sh
> sudo cp -p /etc/nftables.conf /etc/nftables.conf.bak
> sudo sed -i -E '/ip saddr/ s/tcp dport ([0-9]+) accept/tcp dport { \1, 5000 } accept/' /etc/nftables.conf
> sudo diff /etc/nftables.conf.bak /etc/nftables.conf   # one line: the Raft port, now with 5000
> sudo nft -c -f /etc/nftables.conf && sudo systemctl restart nftables
> ```
>
> This loads all rules of the file again, so rules that were only added by hand are lost.

> **Names as endpoints.** KumoMTA before 2026.09.22 takes only IP addresses for a proxy.

## Is it working?

Every minute each node tries its routes: it connects to the proxy, and lets it bind the
address, as KumoMTA does before each connection. Nothing outside the cluster is contacted.
It checks the applied configuration and
the one that waits for **Apply**. The result is on

- **Operations → Cluster Health**, *Routes to the sending addresses* (applied configuration);
- **Tools → Self Test**, *Routes between nodes* (applied configuration);
- **KumoMTA Config**: routes that will fail are listed in the preview, and **Apply** asks first;
- **Alerts**: *Proxy route failing* opens an incident after five minutes. It is on by default.

| Result | What to do |
|---|---|
| no proxy endpoint | `sudo iris proxy install` on the owner node |
| no connection | `sudo iris proxy status` there; is the port open for this node? |
| does not answer as a proxy | another program has the port: correct the endpoint |
| wants a login | set up a proxy without one, behind the firewall |
| does not have the address | add the address to a network interface of the owner, or correct the owner node |
| unknown | the node has not reported for three minutes: is Iris running there? |

If Iris and KumoMTA run in separate containers, Iris may not see the addresses of KumoMTA.
A node without its own address is therefore only a warning.

API: `GET /api/v1/cluster/proxy-routes` (`cluster:read`).
