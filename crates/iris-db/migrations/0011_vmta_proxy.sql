-- Cross-node egress via kumo-proxy (SOCKS5). A VMTA with proxy_server set
-- egresses through that kumo-proxy instead of binding its IP locally, letting
-- the cluster share/distribute egress IPs across nodes.
ALTER TABLE vmtas ADD COLUMN proxy_server text;
