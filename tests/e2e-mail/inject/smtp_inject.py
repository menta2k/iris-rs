#!/usr/bin/env python3
"""One-shot SMTP injector for the iris-rs mail-routing e2e harness.

Submits a single message to a kumod submission listener so the routing/egress
path runs for real. Thin wrapper over stdlib smtplib; all knobs via argv.

  smtp_inject.py --addr kumod-a:2525 --from newsletter@sender.test \
                 --to user@sink.test --header X-Mail-Class:bulk \
                 --subject "hi" --body "hello"

Exit 0 on a 2xx acceptance; non-zero (with the SMTP error) otherwise, so a
scenario can assert that an injection was accepted or rejected.
"""

import argparse
import smtplib
import sys
from email.message import EmailMessage


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--addr", required=True, help="host:port of the kumod listener")
    ap.add_argument("--from", dest="sender", required=True)
    ap.add_argument("--to", dest="rcpt", required=True)
    ap.add_argument("--header", action="append", default=[], help="Name:Value (repeatable)")
    ap.add_argument("--subject", default="iris e2e test")
    ap.add_argument("--body", default="iris mail-routing e2e test message\n")
    ap.add_argument("--timeout", type=float, default=15.0)
    args = ap.parse_args()

    host, _, port = args.addr.partition(":")
    msg = EmailMessage()
    msg["From"] = args.sender
    msg["To"] = args.rcpt
    msg["Subject"] = args.subject
    for h in args.header:
        name, _, value = h.partition(":")
        msg[name.strip()] = value.strip()
    msg.set_content(args.body)

    try:
        with smtplib.SMTP(host, int(port or "25"), timeout=args.timeout) as s:
            s.ehlo("injector.test")
            s.send_message(msg, from_addr=args.sender, to_addrs=[args.rcpt])
    except smtplib.SMTPResponseException as e:
        print(f"REJECTED {e.smtp_code} {e.smtp_error!r}", file=sys.stderr)
        return 10
    except Exception as e:  # noqa: BLE001 - surface any transport failure to the caller
        print(f"ERROR {e}", file=sys.stderr)
        return 1
    print(f"ACCEPTED {args.sender} -> {args.rcpt}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
