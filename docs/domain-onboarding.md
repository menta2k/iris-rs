# Adding a sending domain

Deliverability → **Add Sending Domain** leads through everything a new sending domain needs,
in twelve steps, and shows at every step what Iris finds *right now*. You can leave at any
point and come back: nothing is remembered except your choices, every state is checked again.

Nothing is live for real mail before the last step. Until then only the wizard's own test
message takes the new route.

## The steps

| # | Step | Required | What happens |
|---|------|----------|--------------|
| 1 | Add domain | yes | You type the domain your mail is sent *from* (the From address). |
| 2 | Generate DKIM keys | yes | Iris generates the key pair itself. The private key is stored encrypted and never shown. A domain that already has a key keeps it. |
| 3 | Configure DNS records | – | The records to publish (DKIM, SPF, DMARC), each with its name, value, a copy button and its state. |
| 4 | Verify SPF and DKIM | yes | Iris looks the records up. SPF must allow the sending IPs; DKIM must be the key from step 2. |
| 5 | Configure DMARC | no | A DMARC record is recommended. You can leave the step out. |
| 6 | Configure bounce domain | no | Shows whether signed return addresses are on (Operations Console → Global Settings). It is one setting for all domains. You can leave the step out. |
| 7 | Select VMTA group | yes | The group whose IPs send the mail of this domain. It must be on and have a usable VMTA. |
| 8 | Configure routing | yes | Iris makes a routing rule *From domain = this domain → the group*, switched **off**. Here you also choose the submission listeners whose *Allowed From* list gets the domain. |
| 9 | Run policy simulation | yes | The simulator runs a message of the domain through the saved configuration: it must be accepted, go to the group, and be signed for the domain. |
| 10 | Send test message | yes | One real message to a mailbox you can read. Needs Apply config first, as the test uses the applied configuration. At most 5 an hour per domain. |
| 11 | Verify delivery | yes | The fate of the test from the mail log: delivered, deferred or bounced, with the server's answer and the VMTA used. It must be delivered. |
| 12 | Activate | – | Switches the rule on and puts the domain on the chosen Allowed From lists. Then **Apply config** once more. |

A DNS lookup that fails makes a step *not known yet*, never wrong: try again later.

## How the test message finds its way before the rule is on

While a domain is being set up, the policy holds one extra line for it: a message whose From
address is of that domain **and** that carries a secret header only Iris knows goes to the
chosen group, also through a listener whose Allowed From list does not have the domain yet.
The policy holds only a hash of the secret, and the header is taken off before the message
leaves. Mail without the secret,
which is all mail but the wizard's test, is routed as before. After activation the line is
gone and the rule does the work.

## Routing by From domain

The rule the wizard makes is an ordinary one on Outbound → Routing Rules, with the new match
**From domain (of the message)**. You can make such rules yourself, change the wizard's rule,
or switch it off there. The wizard puts its rule before your other rules, so it decides for all
mail of the domain, exactly as the test showed; give it a higher priority number if another
rule should win. It compares the domain of the header From address, in lower case.

## Abandoning

*Abandon this setup* ends it. Only what the wizard itself made can be removed with it, and
only what you tick: the routing rule is deleted, the DKIM key is switched off (not deleted).
Groups, listeners and DNS records are never touched. An abandoned domain can be started again.

## Rights

Reading needs `dkim:read`; starting `dkim:write`; choices, the test and abandoning
`routing:write`; activating `routing:write` and `vmta:write`; the full simulation
`tools:read`; the list of tests `mail:read`.

## In a cluster

A configuration with a From-domain rule or a domain in setup is format 6. Update all nodes
before you use the wizard: an older node refuses such a configuration and keeps its last one.

## Limits

- Whether the test message was really signed is taken from the simulation of the same
  configuration, not read from the delivered message: the mail log does not record signatures.
  Look at the headers of the received test (`DKIM-Signature: … d=<your domain>`) to be sure.
- The bounce domain is one cluster-wide setting, not one per sending domain.
- API: `/api/v1/onboardings`, described in the OpenAPI document.
