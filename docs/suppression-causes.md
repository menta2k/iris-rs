# Suppression by cause

Iris recognises why a delivery failed and suppresses the recipient by a policy of that cause:
whether, after how many failures within which time, and for how long. Before, one rule covered
all "unclear" failures, and mail for a domain that does not exist was retried for days.

The page is **Monitoring → Suppression Causes**. It needs `suppression:read` to see and
`suppression:write` to change.

## The causes

| Cause | Examples of what the server says | Can suppress |
|---|---|---|
| Domain does not exist | our own lookup finds no such domain; `5.1.2` | yes, the whole domain |
| Mailbox does not exist | `550 5.1.1 user unknown` | yes |
| Mailbox full | `452 4.2.2 over quota` | yes |
| Mailbox disabled or inactive | `5.2.1 account disabled` | yes |
| Refused as spam or by policy | `5.7.1 rejected as spam` | never |
| Our IP or domain is blocked | a blocklist is named, `5.7.25`, `5.7.26` | never |
| Temporary problem | greylisting, rate limits, `4.x.x` | never |
| Not recognised | anything else | decided as before |

The enhanced status code decides first, then the wording. Wording that blames the sender
always wins: a blocked IP never suppresses a recipient, whatever the code says.

If Iris takes an answer of one of your receivers for the wrong cause, add a rule under
**Monitoring → Bounce Rules** with the action *Take it for a cause*. The first rule that
matches gives the cause; the policy of that cause then decides.

## A policy

- **Mode.** *On* suppresses. *Watch* suppresses nothing and shows what would have been
  suppressed, so that you can see the effect of a policy before you switch it on. *Off*: as
  before this page existed (the settings for hard bounces and unclear failures in Global
  settings, and your bounce rules).
- **After how many failures, within how many hours.** Failed attempts count, not only final
  bounces: a mailbox that is full on three attempts within three days reaches a threshold of
  three with one message. A delivery to the address sets its count back to zero.
- **For how long**, in up to three steps. With `7 days`, then `30 days`, an address that fails
  again after its suppression ended is suppressed for 30 days. The last step can be *for
  good*. After a year without a suppression the steps start from the first again.

What a new installation starts with, and what an upgrade sets unless you had switched
*Auto-suppress hard bounces* off (then the first three start as *Off* or *Watch*):

| Cause | Policy |
|---|---|
| Domain does not exist | on: the whole domain at once, for 30 days |
| Mailbox does not exist | on: at once, for the suppression duration of Global settings |
| Mailbox disabled or inactive | on: at once, for the same duration |
| Mailbox full | watch: 3 failures within 3 days; 7 days, then 30 days |

A suppression made by a policy never shortens or replaces an entry that lasts longer or that
was made by hand, by an import or by a complaint.

## What KumoMTA does, after Apply config

A change of a policy is followed by Iris within seconds. Three things are done by KumoMTA and
need **Apply config** (in a cluster: after all nodes are updated):

- **Failed attempts reach Iris** although *Record message details* is off. They are then also
  listed in Mail Logs (type *TransientFailure*).
- **Mail that waits for a suppressed recipient is ended** at its next failed attempt, and
  logged as a bounce with the answer `550 5.1.1 iris: recipient is suppressed`. This bounce
  itself counts for nothing. While at least one policy is on.
- **Mail for a domain that does not exist is refused when it is submitted**, with
  `550 5.1.2 iris: domain … does not exist`, and for a domain that declares it accepts no mail
  with `556 5.1.10`. While the policy of that cause is on. Only a plain "no such domain" of our
  own name lookup refuses: when the name service fails or does not answer, the mail is
  accepted and tried as before. The answer for a domain is kept for five minutes.

A whole domain is suppressed (an entry `@example.com`) only when our own lookup proved that
it does not exist, never because another server said so. Remove the entry under Domain Safety →
Suppressions if the domain exists again earlier than the entry ends.

KumoMTA looks for an entry of a whole domain only while at least one policy is on or on
watch. If you switch all of them off, remove such entries: they would no longer refuse mail.

A node may accept one more message for a recipient within a minute after the suppression was
made, because it keeps the answer of its last lookup that long. That message is then ended as
described above.

## Where the cause is shown

- **Mail Logs**: under the answer, in the detail, and as a filter under *More filters*.
- **Message Search**: with every attempt and result of a message.
- **Suppressions**: the reason of an entry, such as `mailbox full (3 failures, step 1 of 2)`.
- **Suppression Causes**: per cause the failures, suppressions and "would be" of the last 7
  days, the latest decisions, and *Try an answer*, which says what Iris takes a pasted server
  answer for and what would happen.

## How long mail is retried

Operations Console → Global Settings → **Retry mail for**: from 10 minutes to 30 days, or empty
for KumoMTA's own 7 days. It takes effect with Apply config, also for mail that already waits.
KumoMTA tries again after 20 minutes, then 40, then 80 and so on, and gives a message up (type
*Expiration* in Mail Logs) as soon as its next attempt would come after this time. An expired
message suppresses nobody.

## API

- `GET /api/v1/suppression-causes`: the causes with policy and numbers.
- `PUT /api/v1/suppression-causes/{cause}`: `mode` (`off`, `watch`, `on`), `threshold` (1 to
  100), `period_secs` (left out when the threshold is 1) and one to three `durations` in seconds
  (0: for good, only as the last).
- `GET /api/v1/suppression-causes/events`: the latest decisions.
- `POST /api/v1/bounce-rules/test` also returns `cause`, `outcome` and `summary`.
- `GET /api/v1/mail-records?cause=mailbox_full`; records and timelines carry `cause`.
- `PUT /api/v1/global-settings`: `max_retry_secs` (null or 600 to 2592000).
