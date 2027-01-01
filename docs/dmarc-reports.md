# DMARC reports and complaints by mail

Receivers such as Google and Microsoft send a daily aggregate report to the address in the
`rua=` tag of your DMARC record. Iris reads these reports when they arrive on one of its
**bounce domains**, and shows them under Deliverability → DMARC Reports.

## Set it up

1. Have a bounce domain that delivers to Iris: the default bounce domain of Signed Return
   Addresses, or one per sending domain. Its MX record points at your nodes.
2. Put an address of that domain into the DMARC record of the sending domain. The part before
   the `@` does not matter:

   ```
   _dmarc.example.com.  TXT  "v=DMARC1; p=none; rua=mailto:dmarc@bounce.example.com"
   ```

3. Only if the report address is outside the sending domain (for example reports for
   `example.com` go to `bounce.example.org`): receivers ask that other domain for consent
   first. Publish it once per sending domain:

   ```
   example.com._report._dmarc.bounce.example.org.  TXT  "v=DMARC1"
   ```

Reports usually arrive once a day per receiver, so the page fills within a day or two.

## What happens to a report

- The mail shows in Mail Logs as a reception for the report address.
- Iris unpacks the attachment (gzip, zip or plain XML) and stores the report: who sent it, for
  which domain, and one row per sending IP with the count, the disposition and the DKIM and
  SPF results.
- A report that arrives twice replaces itself.
- Mail on a bounce address that is not a report is handled as a bounce, as before.

## Read the page

Sending domains → DMARC reports. Above the list of reports, the page counts them together:

| Part | Meaning |
|---|---|
| Messages | Mail that receivers saw in the name of your domains, yours or not. |
| DMARC pass | The share where DKIM or SPF passed in the name of the domain. Green from 95%, yellow from 85%, red below. A little failure is normal (forwarding, mailing lists). |
| SPF pass, DKIM pass | Each check on its own. Low SPF with high DKIM is common when mail is forwarded. |
| What receivers did | Accepted (none), quarantined or rejected, as the receiver applied the policy. |
| Messages per day | By the day (UTC) a report's period began, split into passed and not passed. |
| Largest sending addresses | The 25 addresses with the most mail. An address you do not know with only failures is someone else using your domain. |
| By domain, By reporter | Choose a row to see only that domain or that reporter's reports. |

The filters are domain, reporter and period. The domain also narrows the list of reports below;
the reporter and the period narrow the numbers only.

## Limits

- Anybody can send mail to the report address, so a report is information, not proof. It never
  suppresses anyone and changes no setting.
- An attachment that unpacks to more than 20 MB is not read, and at most 10,000 rows of one
  report are kept.
- Forensic (failure) reports, the `ruf=` tag, are not read.
- Reports that arrived before v0.20.0 were filed as bounces and are not converted.

## Complaints (feedback loops)

A feedback-loop complaint that arrives on a bounce domain is recognised in the same way and
shows under Deliverability → Feedback Reports. Register an address of a bounce domain, for
example `fbl@bounce.example.com`, with the mailbox providers that offer a loop.

A complaint is mail that anybody can write, so it suppresses an address only when it proves
which message it is about: it must carry a return address that Iris signed (Signed Return
Addresses must be on), and that message must be in Mail Logs. Then the recipient of that
message is suppressed, whatever the complaint claims. Any other complaint is recorded as
unverified and suppresses nobody.
