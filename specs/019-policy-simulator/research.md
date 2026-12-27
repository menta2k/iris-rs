# Research: Policy simulator

- **D1 Embedded Lua.** Rejected: `kumod --script`, which can run Lua with the real functions but needs kumod on the machine where Iris runs, starts a process per request, and could reach Redis and the network. Rejected: own evaluation of rules in Rust, which could disagree with the policy.
- **D2 Same interpreter family.** kumod uses `mlua` with Lua 5.4. The policy uses plain Lua: string functions, `pcall`, `os.time`, `os.getenv`.
- **D3 The `kumo` module** records handlers from `kumo.on` and returns plain tables from `make_*`. `kumo.reject` raises an error that carries code and text; a `pcall` in the policy hides it, as in kumod. That the time is over, or that something is not known, cannot be hidden.
- **D4 Unknown functions.** An access to a missing `kumo` function creates one that ends the run and names it.
- **D5 Suppressions.** `require 'redis'` returns a connection that answers `EXISTS suppress:<address>` from the real list, warm-up limits from their values, and refuses everything else.
- **D6 Sandbox.** New state for each run without `io`, `os.execute`, `load` of files; memory limit; stop after 2 seconds by an instruction hook. `os.getenv` returns a placeholder.
- **D7 Proof.** The same messages go through a real kumod with the same policy; its log records give decision, queue and source.
