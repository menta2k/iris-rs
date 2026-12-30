# Mail over HTTP, as GreenArrow does it

Iris takes mail over HTTP in three ways. All use the injection credentials from
**Access & Security → Injection API** and hand the mail to the KumoMTA of the same node.

| Path | For |
|---|---|
| `/api/v1/send.json` | Clients of GreenArrow's [HTTP Submission API](https://www.greenarrowemail.com/docs/greenarrow-engine/API-V3/HTTP-Submission-API) |
| `/api/inject` | Clients of the Go version of Iris |
| `/api/v1/inject` | A complete message with a list of recipients ([details](configuration.md#injecting-mail-post-apiv1inject)) |

## Send a mail

```bash
curl -s http://IRIS:8080/api/v1/send.json -H 'Content-Type: application/json' -d '{
  "username": "NAME", "password": "PASSWORD",
  "message": {
    "subject": "Your order",
    "text": "Thank you.", "html": "<p>Thank you.</p>",
    "from_email": "shop@example.com", "from_name": "Shop",
    "to": [{ "email": "buyer@example.net", "name": "Buyer" }],
    "mailclass": "orders",
    "idempotence_key": "order-1001"
  }
}'
```

```json
{"success":1,"message_id":"…","duplicate":0,"result_reason":"success_immediate"}
```

`success: 1` means that KumoMTA has the mail. Mail Logs shows whether it was delivered.

`mailclass` chooses the route: it is written to the headers `X-Mail-Class` and
`X-GreenArrow-MailClass`, so a routing rule on either of them applies.

With `messages` instead of `message`, up to 500 mails go in one request, each with its own
result. All fields and answers are in the
[contract](../specs/035-greenarrow-injection/contracts/send-json.md).

## A port of its own

By default the paths are on the port of the admin API. To separate them, set on each node in
`/etc/iris/iris.env`:

```bash
IRIS_INJECTION_HTTP_ADDR=:8025
```

then `sudo systemctl restart iris`. The injection port has only the three paths and the
health checks; the admin port then answers 404 for them. **Move the clients in the same step.**
Self Test and the log at the start show the address. If the port is in use, Iris does not
start and names the setting.

`10.0.0.1:8025` listens on one address only. To let in only the servers that send mail, with nftables:

```
tcp dport 8025 ip saddr { 10.0.0.20, 10.0.0.21 } accept
tcp dport 8025 drop
```

Put these lines before any general `accept`. The port speaks plain HTTP and the password is in
the request, so use it in a private network, or behind a reverse proxy with TLS.

Iris does not limit how often a client can try passwords. `send.json` answers 200 to a wrong one
too, so a limit in a proxy or in fail2ban must look at the log of Iris: `injection refused`.

## Move a GreenArrow client to Iris

1. Create an injection credential with the name and password that the client uses.
2. Use **Apply config** if the submission listener requires a password; KumoMTA learns
   new passwords only then.
3. Change the address in the client to `http://IRIS:8025/api/v1/send.json`.
4. Send one mail and look at it in Mail Logs: route, VMTA and result.

Clients of the Go version keep the path `/api/inject`. With `IRIS_INJECTION_HTTP_ADDR=:8025`
the port is the same as before too.

## Send again after an error

| `result_reason` | Send again? |
|---|---|
| `internal_error`, `aborted_after_throttled`, `skipped_…`, `duplicate_in_progress` | Yes, later |
| `message_validation_error`, `request_error` | No, it fails again |

If the connection to KumoMTA breaks at the wrong moment, nobody knows whether the mail was taken.
**With an `idempotence_key`, sending again is safe**: the same key is accepted once in four hours,
on any node of the cluster. If the outcome is unknown, the answer stays
`duplicate_in_progress` for these four hours, because a missing mail can be sent again under a
new key, but a second one cannot be taken back. If a node of Iris
stops during a request, its keys are free again after two minutes. Keys need Valkey; without it, only messages with
a key fail.

## Differences from GreenArrow

- Templates (`individualize_messages`, `variables`) and `route` are refused with
  `message_validation_error`. Use `mailclass` instead of `route`.
- `rejected` names recipients that KumoMTA refused, such as suppressed ones. If all are refused,
  the message fails.
- The sender domain must be in *Allowed From domains* of the listener, if that list is set.
- With `mime` but without `return_path`, bounces go to the address in `From`.
- The answer has the type `application/json`; GreenArrow sends `text/html`.
- `injection_method` and `received_header` are accepted without effect.
- A request may have 25 MB, also after decompression. A message may have as many recipients as the
  credential allows, 100 headers and 100 attachments. A header may be given only once, and `mime`
  may have only one `From`.
