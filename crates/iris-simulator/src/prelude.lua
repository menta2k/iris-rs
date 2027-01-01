-- Plays the part of kumod for one message: calls the handlers of the policy in kumod's
-- order and records what they ask for. Nothing leaves this file.
local start_policy, input, host = ...

local steps, unknown, handlers, listeners = {}, {}, {}, {}
local result = { decision = 'unknown', steps = steps, unknown = unknown,
  sources = {}, signatures = {}, headers_added = {} }

local function step(event, text) steps[#steps + 1] = { event = event, text = text } end

-- What the simulator does not know ends the run, also inside of a pcall.
local function missing(name)
  for _, n in ipairs(unknown) do if n == name then error('simulator: ' .. name) end end
  unknown[#unknown + 1] = name
  error('simulator: ' .. name)
end
local function strict(t, prefix)
  return setmetatable(t, { __index = function(_, k) missing(prefix .. tostring(k)) end })
end
local function same(t) return t end
local function nothing() end

local function address(text)
  local user, domain = text:match('^(.*)@([^@]*)$')
  domain = (domain or ''):lower()
  if user then text = user .. '@' .. domain end
  return setmetatable({ user = user or '', domain = domain, email = text },
    { __tostring = function() return text end })
end

local function meta_store(meta, on_set)
  return strict({
    get_meta = function(_, k) return meta[k] end,
    set_meta = function(_, k, v)
      meta[k] = v
      if on_set then on_set(k, v) end
    end,
  }, 'conn_meta:')
end

------------------------------------------------------------------ modules of the policy
local kumo = {
  on = function(event, f)
    handlers[event] = handlers[event] or {}
    table.insert(handlers[event], f)
  end,
  reject = function(code, text)
    error(setmetatable({ reject = true, code = code, text = text },
      { __tostring = function() return code .. ' ' .. text end }))
  end,
  start_esmtp_listener = function(l) listeners[#listeners + 1] = l end,
  start_http_listener = nothing, define_spool = nothing, configure_redis_throttles = nothing,
  make_listener_domain = same, make_queue_config = same, make_egress_pool = same,
  make_egress_source = same, make_egress_path = same,
  memoize = same,
  json_parse = host.json_parse,
  log_error = function(text) step('log', tostring(text)) end,
  -- No hashing here: the simulator is given the hash of an onboarding token in place of
  -- the token, so that a token never enters a simulation.
  digest = strict({ hmac_sha256 = function() return ('0'):rep(64) end, sha256 = function(s) return { hex = s } end }, 'kumo.digest.'),
  dkim = strict({ rsa_sha256_signer = same }, 'kumo.dkim.'),
  cidr = strict({ make_map = function(map)
    return setmetatable({}, { __index = function(_, ip)
      for cidr, value in pairs(map) do if host.in_cidr(cidr, ip) then return value end end
    end })
  end }, 'kumo.cidr.'),
}

-- Whether a domain exists is known only when mail arrives.
kumo.dns = strict({ lookup_mx = function(domain)
  step('domain', 'KumoMTA looks up whether ' .. tostring(domain) .. ' exists when mail arrives. The simulator takes the domain to exist.')
  return { hosts = { 'mx.' .. tostring(domain) } }
end }, 'kumo.dns.')

-- Only the spam scanner is ever asked, and gets the answer that the message assumes.
kumo.http = strict({ build_client = function()
  return strict({ post = function(_, url)
    local request = {}
    local function set() return request end
    request.header, request.body, request.timeout = set, set, set
    request.send = function()
      if not url:match('/checkv2$') then missing('an HTTP request') end
      step('scan', 'The spam scanner is assumed to say "' .. input.spam_action .. '".')
      return strict({
        status_is_success = function() return true end,
        text = function() return input.spam_answer end,
      }, 'response:')
    end
    return strict(request, 'request:')
  end }, 'client:')
end }, 'kumo.http.')

local function redis_query(_, command, key)
  if command == 'XADD' then return 'simulated' end
  if command == 'EXISTS' and key:match('^suppress:') then
    if input.suppressed == nil then
      step('suppression', 'Whether the recipient is suppressed was not checked: you may not see suppressions.')
      return 0
    end
    -- Iris's answer covers the address and its whole domain (`@domain`), so the second
    -- question of the policy adds nothing.
    if key:match('^suppress:@') then return 0 end
    local hit = key == 'suppress:' .. input.recipient:lower() and input.suppressed
    step('suppression', hit and 'The recipient is suppressed.' or 'The recipient is not suppressed.')
    return hit and 1 or 0
  end
  local id = command == 'GET' and key:match('^iris:warmup:(.+)$')
  -- Iris says so for those that are completed or deleted.
  if id then return input.warmups[id] or 'none' end
  missing('redis ' .. tostring(command))
end

-- A policy must not catch that it was stopped, or that something is not known.
local function guarded_pcall(...)
  local returned = table.pack(pcall(...))
  if host.expired() then error('the time is over', 0) end
  if #unknown > 0 then error('simulator: ' .. unknown[1], 0) end
  return table.unpack(returned, 1, returned.n)
end

local shaping = {}
local modules = {
  kumo = strict(kumo, 'kumo.'),
  redis = strict({ open = function() return strict({ query = redis_query }, 'redis:') end }, 'redis.'),
  ['policy-extras.log_hooks'] = strict({ new = nothing }, 'log_hooks.'),
  ['policy-extras.shaping'] = strict({ setup_with_automation = function()
    return strict({ setup_publish = nothing, get_egress_path_config = shaping }, 'shaper.')
  end }, 'shaping.'),
}

local env = {
  assert = assert, error = error, ipairs = ipairs, next = next, pairs = pairs, pcall = guarded_pcall,
  select = select, tonumber = tonumber, tostring = tostring, type = type,
  string = string, table = table, math = math,
  os = strict({
    time = function() return input.now end,
    -- The policy reads passwords and keys from there.
    getenv = function() return 'simulated' end,
  }, 'os.'),
  require = function(name) return modules[name] or missing("require '" .. tostring(name) .. "'") end,
}
env._G = env
strict(env, 'global ')

------------------------------------------------------------------ calling handlers
-- Returns whether the message goes on, and what the handler returned.
local function call(event, ...)
  for _, handler in ipairs(handlers[event] or {}) do
    local ok, value = pcall(handler, ...)
    if #unknown > 0 then return false end
    if not ok then
      if type(value) == 'table' and value.reject then
        result.decision, result.code, result.text = 'refused', value.code, value.text
      else
        step('error', 'The policy fails: ' .. tostring(value))
        result.decision, result.code = 'refused', 421
        result.text = '4.3.0 technical difficulties'
      end
      return false
    end
    if value ~= nil then return true, value end
  end
  return true
end

local function refuse(code, text, why)
  result.decision, result.code, result.text = 'refused', code, text
  if why then step('decision', why) end
end

-- What a line of the policy compared, in words.
local REASONS = {
  { "if iris_setup and", 'it is the test message of a domain that is being set up' },
  { "iris_from_domain%(msg%) == '(.-)' then", 'the From address is of the domain %s' },
  { "get_first_named_header_value%('(.-)'%) == '(.-)' then", 'the header %s is "%s"' },
  { "recipient%(%)%.user.- == '(.-)' then", 'the recipient is %s' },
  { "recipient%(%)%.domain == '(.-)' then", 'the domain of the recipient is %s' },
  { "received_from.- == '(.-)' then", 'the client has the address %s' },
}
local function reason(line, group)
  -- The condition is in this line, or in one before it.
  for n = line, math.max(1, line - 12), -1 do
    local text = host.policy_line(n)
    -- Policies of earlier versions have all rules in one line.
    if group and select(2, text:gsub("set_meta%('tenant'", '')) > 1 then
      local found = {}
      for rule in text:gmatch("if msg:get_meta%('tenant'%) == nil and .-set_meta%('tenant', '.-'%) end") do
        if rule:sub(-(#group + 7)) == "'" .. group .. "') end" then found[#found + 1] = rule end
      end
      if #found ~= 1 then return '' end
      text = found[1]
    end
    for _, r in ipairs(REASONS) do
      local a, b = text:match(r[1])
      if a then return ', because ' .. r[2]:format(a, b) end
    end
    if text:match('^%s*end') and n < line then break end
  end
  return ''
end

------------------------------------------------------------------ the message
-- Whether a routing rule chose where the mail goes.
local ruled, rule = false, nil
local function make_message(meta)
  local sender, recipient = address(input.sender), address(input.recipient)
  local added = result.headers_added
  local function header(name)
    for _, list in ipairs { added, input.headers } do
      for _, h in ipairs(list) do if h.name:lower() == name:lower() then return h.value end end
    end
  end
  local function on_set(key, value)
    if key == 'tenant' and value ~= '' then
      if not value:match('%-pin%-') then
        ruled = true
        step('routing', (rule and 'The routing rule "' .. rule .. '"' or 'A routing rule') .. ' chooses the group ' .. value .. reason(host.line(), value) .. '.')
      end
    elseif key == 'iris_rule' then
      rule = value
      if value ~= '' then result.policy_rule = value end
    elseif key == 'iris_route_kind' then
      result.route = value
      step('route', 'An inbound route of the type ' .. value .. ' is used' .. reason(host.line()) .. '.')
    elseif key == 'iris_route_dest' then
      result.destination = value
    elseif key == 'queue' and value == 'iris_dsn_catcher' then
      result.route = 'bounce'
      step('route', 'This is a bounce for mail that was sent. Iris evaluates it.')
    end
  end
  local store = meta_store(meta, on_set)
  return strict({
    get_meta = store.get_meta, set_meta = store.set_meta,
    id = function() return input.id end,
    sender = function() return sender end,
    recipient = function() return recipient end,
    set_sender = function(_, text)
      sender = address(text)
      result.sender_after = text
      step('sender', 'The sender is replaced, so that bounces come back to this server. The zeros stand for a signature.')
    end,
    from_header = function()
      local value = header('From')
      if value then return host.parse_from(value) end
    end,
    get_first_named_header_value = function(_, name) return header(name) end,
    remove_all_named_headers = function() end,
    prepend_header = function(_, name, value)
      table.insert(added, 1, { name = name, value = tostring(value) })
    end,
    -- Spec 036: the only repair the policy asks for is a missing Message-ID.
    check_fix_conformance = function(_, _check, fix)
      if tostring(fix or ''):find('MISSING_MESSAGE_ID_HEADER', 1, true) and not header('Message-ID') then
        added[#added + 1] = { name = 'Message-ID', value = '<' .. input.id .. '@simulator>' }
        step('header', 'The message has no Message-ID, so one is added before signing. The real one differs.')
      end
    end,
    get_data = function() return '' end,
    dkim_sign = function(_, signer)
      table.insert(result.signatures, { domain = signer.domain, selector = signer.selector })
    end,
  }, 'msg:')
end

------------------------------------------------------------------ receiving
local function find_listener()
  if not input.listener then return listeners[1] end
  for _, l in ipairs(listeners) do if l.listen == input.listener then return l end end
end

local function may_relay(listener, via, conn)
  for _, cidr in ipairs(listener.relay_hosts or {}) do
    if host.in_cidr(cidr, input.client_ip) then
      step('relay', 'The client may send to every address (relay hosts of the listener).')
      return true
    end
  end
  local go, domain = call('get_listener_domain', address(input.recipient).domain, via, conn)
  if not go then return nil end
  if domain and domain.relay_to then
    step('relay', input.login and 'Mail to this recipient is taken because of the login.'
      or 'Mail to this domain is taken from everyone.')
    return true
  end
  return false
end

local function receive()
  if not call('init') then return end
  local listener = find_listener()
  if not listener then
    step('listener', input.listener and ('This configuration has no listener ' .. input.listener .. '.')
      or 'This configuration has no listener, so it takes no mail.')
    return
  end
  local via = listener.listen:gsub('^0%.0%.0%.0:', '192.0.2.1:'):gsub('^%[?::%]?:(%d+)$', '[2001:db8::1]:%1')
  result.listener = listener.listen
  step('listener', input.client_ip .. ' connects to ' .. listener.listen .. '.')
  local meta = { received_from = host.peer(input.client_ip), received_via = via }
  local conn = meta_store(meta)

  if input.login then
    local go, valid = call('smtp_server_auth_plain', '', input.login, 'simulated', conn)
    if not go then return end
    if not valid then
      return refuse(535, '5.7.8 AUTH invalid', 'There is no SMTP user ' .. input.login .. '.')
    end
    meta.authz_id, meta.authn_id = '', input.login
    step('login', input.login .. ' logs in. The password is assumed to be right.')
  end
  if not call('smtp_server_mail_from', address(input.sender), conn) then return end
  local relay = may_relay(listener, via, conn)
  if relay == nil then return end
  if not relay then
    return refuse(550, '5.7.1 relaying not permitted for ' .. input.client_ip,
      'The client may not send to this recipient: it is no relay host, has no login, and no inbound route takes this domain.')
  end
  if not call('smtp_server_rcpt_to', address(input.recipient), conn) then return end

  local msg = make_message(meta)
  if not call('smtp_server_message_received', msg, conn) then return end
  result.decision = 'accepted'
  return meta
end

------------------------------------------------------------------ sending
local LIMITS = { 'connection_limit', 'max_message_rate', 'max_connection_rate', 'max_deliveries_per_connection' }

local function describe(entry, domain, total)
  local go, source = call('get_egress_source', entry.name)
  if not go then return end
  local out = { name = entry.name, share = total > 0 and (entry.weight or 1) / total or 0,
    ip = source.source_address or source.socks5_proxy_source_address,
    proxy = source.socks5_proxy_server, ehlo = source.ehlo_domain, limits = {} }
  local path = (handlers.get_egress_path_config or {})[1]
  if path == shaping then return out end
  local config
  go, config = call('get_egress_path_config', domain, entry.name, domain)
  if not go then return end
  if config then
    out.tls, out.ehlo = config.enable_tls, config.ehlo_domain or out.ehlo
    for _, name in ipairs(LIMITS) do
      if config[name] then table.insert(out.limits, name .. ' ' .. tostring(config[name])) end
    end
    for name, rate in pairs(config.additional_source_selection_rates or {}) do
      local what = name:match('^iris%-warmup') and 'warm-up ' or ''
      table.insert(out.limits, what .. rate)
    end
  end
  return out
end

local function pool_entries(name)
  local go, pool = call('get_egress_pool', name)
  if not go then return end
  local total = 0
  for _, e in ipairs(pool.entries) do total = total + (e.weight or 1) end
  return pool.entries, total
end

local function send(meta)
  local domain, tenant = address(input.recipient).domain, meta.tenant
  local campaign, routing = meta.campaign, meta.routing_domain
  local queue = meta.queue
  if queue then
    -- The name says everything then, as `campaign:group@domain!routing domain`.
    local rest, last = queue:match('^(.-)!(.*)$')
    routing, rest = last, rest or queue
    local before, name = rest:match('^(.*)@(.-)$')
    domain, campaign, tenant = name or rest, nil, before
    if before and before:find(':', 1, true) then campaign, tenant = before:match('^(.-):(.*)$') end
  else
    queue = (campaign and campaign .. ':' or '') .. (tenant and tenant .. '@' or '') .. domain
      .. (routing and '!' .. routing or '')
  end
  result.queue = queue
  local go, config = call('get_queue_config', domain, tenant, campaign, routing)
  if not go then return end
  config = config or {}
  local protocol = config.protocol or {}
  if protocol.maildir_path then
    return step('delivery', 'It is written to the mailbox ' .. protocol.maildir_path .. '.')
  elseif protocol.custom_lua then
    return step('delivery', result.route == 'webhook' and 'It is sent to the address of the webhook.' or 'Iris takes it.')
  elseif protocol.smtp then
    step('delivery', 'It is sent to ' .. table.concat(protocol.smtp.mx_list or {}, ', ') .. '.')
  end

  if (handlers.get_egress_path_config or {})[1] == shaping then
    step('limits', 'Traffic shaping automation decides about limits and encryption. It is not simulated.')
  end

  local pool = config.egress_pool
  if not pool then
    result.egress_origin = 'server_default'
    return step('pool', 'No routing rule applies, so the mail leaves from the default address of the server.')
  end
  local entries, total = pool_entries(pool)
  if not entries then return end
  local base, pinned = pool:match('^(.+)%-pin%-(.+)$')
  result.egress_origin = ruled and 'rule' or 'default'
  if not ruled then
    step('pool', 'No routing rule applies, so the mail uses the default route, ' .. (base or pool) .. '.')
  end
  if base then
    local all, sum = pool_entries(base)
    if not all then return end
    if #all > 0 then
      pool, entries, total = base, all, sum
      step('pool', 'Each message stays with one sending address. This one would use ' .. pinned .. '; others are spread by the shares.')
    end
  end
  result.pool = pool
  if #entries == 0 then
    step('pool', 'The group ' .. pool .. ' has no sending address in this configuration, so the mail would wait.')
  end
  for _, entry in ipairs(entries) do
    local source = describe(entry, domain, total)
    if not source then return end
    table.insert(result.sources, source)
  end
end

local ok, err = pcall(start_policy, env)
if ok then
  local meta = receive()
  if meta and #unknown == 0 then send(meta) end
elseif #unknown == 0 then
  step('error', 'The policy cannot be loaded: ' .. tostring(err))
end
if #unknown > 0 then
  result.decision, result.code, result.text = 'unknown', nil, nil
  step('error', 'The policy uses something that the simulator does not know, so the result is unknown: ' .. table.concat(unknown, ', ') .. '.')
end
return result
