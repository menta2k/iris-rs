# TBD: KumoMTA TSA for warm-up

**Status:** to be decided. Nothing here is built. Written 2026-12-28 against Iris v0.5.0
and KumoMTA 2026.12.14.

**Question:** should Iris use KumoMTA's Traffic Shaping Automation (TSA) for the warm-up
of new sending addresses, instead of or together with its own warm-up (spec 016)?

**Verdict:** do not replace the warm-up of Iris with TSA. Add TSA on top of it as a brake.
TSA has no schedule and no daily limit; it only reacts to what providers answer. The
warm-up of Iris has a schedule, but reacts late and to the whole address.

## What is known, and how

| Fact | Source |
|---|---|
| With shaping on, Iris refuses to start a warm-up (`SHAPING_ACTIVE`) | `crates/iris-api/src/handlers/warmup.rs` |
| With shaping on, the shaper decides the path settings, so the EHLO name and TLS mode of a VMTA and the TLS policies per domain are not used | read from `crates/iris-policy/src/templates/policy.lua.jinja`; not tested |
| Automation rules (Outbound → Automation) are stored, but never reach KumoMTA | no use of them in `crates/iris-policy` |
| Iris does not install `tsa_init.lua` and Self Test does not check the daemon | `bin/iris/src/doctor.rs`, `deploy/` |
| A node sends its log records to `/publish_log_v1`, reads `/get_config_v1/shaping.toml` and gets suspensions over a websocket | `policy-extras/shaping.lua` in the KumoMTA image |
| An override of TSA is written per sending source and destination (`["example.com".sources."name"]`, `[provider.yahoo.sources."name"]`) | source of `tsa-daemon` (`state.rs`) |
| A rule has a regex on the answer of the provider, an action (`Suspend`, `SetConfig`, `SetDomainConfig`, `SetProviderConfig`, bounce and tenant forms), a trigger (immediate or a threshold such as `2/hr`) and a duration | KumoMTA docs, read as summaries: check the exact syntax on the live pages |
| The docs have no recipe for a warm-up with TSA | KumoMTA docs |

Not known:

- What KumoMTA does while its TSA daemon cannot be reached. The docs do not say.
- Whether `SetConfig` can lower `max_message_rate` for one source. The daemon takes any
  path option, but this was not tried.
- Nothing here was run against a TSA daemon.

## Comparison

### Warm-up of Iris (today)

For it:

- A plan: a number per day and address, which moves on without Apply.
- Mail over the number leaves through the other addresses of the group.
- The number holds for the whole cluster, and stays if Redis is away.
- Tested against a real KumoMTA. No further service.
- The simulator and the page of the address know it.

Against it:

- One number per address for all destinations. Gmail and Microsoft take very different ramps.
- It notices trouble late: bounce rates and blocklists are judged on a timer.
- It reacts to the whole address: pause and one step back, also if one provider complained.
- It cannot be used together with traffic shaping.

### TSA alone

For it:

- Reacts within seconds to the very answer, such as a rate limit code.
- Acts on one address at one provider, and ends by itself after the set time.
- Its state is shared between the nodes.
- KumoMTA maintains rules for the large providers.

Against it:

- No schedule, no number per day, no "day 3 of 30".
- It only brakes. It never decides that an address may send more.
- A warm-up that only reacts sends until a provider objects, which a warm-up should avoid.
- One more daemon per node or cluster.
- Rules match the text of answers and need care when providers change it. Regional
  providers probably need own rules.
- In Iris, shaping drops settings of the VMTAs today (see above).

### Both together

Iris keeps the plan and the number per day. TSA brakes one address at one provider, and
Iris does not move on to the next step while a brake is active.

- For it: a planned ramp and a fast, narrow reaction.
- Against it: the most work. It changes how the policy is generated and needs tests with
  a daemon.
- Against it: two systems limit the same address. The page of the address must say which
  one holds mail back.

## Proposed steps

1. Worth doing in any case:
   - Shaping keeps the EHLO name, TLS mode and TLS policies of the VMTAs.
   - A warm-up can run while shaping is on.
   - Stored automation rules reach KumoMTA, in a shaping file that Iris generates.
2. Only if the volume justifies it:
   - A plan per provider.
   - The page of an address shows suspensions and overrides of TSA.
   - A warm-up waits while TSA brakes its address.
   - Iris installs `tsa_init.lua`, and Self Test checks the daemon.

Step 2 pays off for large volumes to the big providers from new addresses. For a few
addresses with modest volume, step 1 is enough.

## To decide

- Is a TSA daemon in use, or planned?
- Is the volume to single providers large enough for plans per provider?
- Do step 1 as a spec of its own?

The default policy must stay byte-identical (rule for every spec).
