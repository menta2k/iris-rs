# Quickstart: Signed return addresses

1. **Operations**: enter `bounce.kumo2.{domain}`, turn on **Signed return addresses**, save.
2. Create the DNS records that are listed below it.
3. **Tools → Self Test**: the bounce domains pass.
4. **Apply config**. KumoMTA restarts once.
5. Send a mail to an address you can read: `Return-Path` is `b+…@bounce.kumo2.<domain>`.

Tests: `cargo test -p iris-core return_address`, `cargo test -p iris-policy --test return_address`, `cargo test -p iris-workers --test return_address`, `cargo test -p iris-api --test contract -- return_address`.
