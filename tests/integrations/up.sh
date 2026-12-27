#!/usr/bin/env bash
# Start the test services of spec 010. Stop them with: docker compose down -v
set -euo pipefail
cd "$(dirname "$0")"
umask 077
mkdir -p certs

if [[ ! -f certs/greenmail.p12 ]]; then
    # A throwaway authority and a certificate for localhost, valid for tests only.
    openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=iris test CA" \
        -addext basicConstraints=critical,CA:TRUE -keyout certs/ca.key -out certs/mail-ca.pem 2>/dev/null
    openssl req -newkey rsa:2048 -nodes -subj "/CN=localhost" \
        -keyout certs/mail.key -out certs/mail.csr 2>/dev/null
    openssl x509 -req -in certs/mail.csr -CA certs/mail-ca.pem -CAkey certs/ca.key -CAcreateserial -days 3650 \
        -extfile <(echo "subjectAltName=DNS:localhost,DNS:greenmail,IP:127.0.0.1") -out certs/mail.pem 2>/dev/null
    openssl pkcs12 -export -name greenmail -passout pass:changeit \
        -in certs/mail.pem -inkey certs/mail.key -out certs/greenmail.p12
fi

# GreenMail runs as another user.
chmod 755 certs && chmod 644 certs/greenmail.p12
docker compose up -d
docker cp "$(docker compose ps -q pebble)":/test/certs/pebble.minica.pem certs/pebble-ca.pem
cat certs/mail-ca.pem certs/pebble-ca.pem > certs/ca.pem
chmod 644 certs/ca.pem

for port in 53025 53993 54000 58055 54080; do
    for _ in $(seq 60); do
        (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && continue 2
        sleep 0.5
    done
    echo "port $port did not open" >&2
    exit 1
done
echo "ready"
