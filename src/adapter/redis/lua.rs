// Rotate the token on each first-local join. A pending last-leave check
// can only release the claim it observed before asking the other nodes.
pub(super) const CLAIM_OCCUPANCY: &str = r#"
local occupied = redis.call('EXISTS', KEYS[1])
redis.call('SET', KEYS[1], ARGV[1], 'EX', ARGV[2])
return 1 - occupied
"#;

pub(super) const RELEASE_OCCUPANCY: &str = r#"
if redis.call('GET', KEYS[1]) ~= ARGV[1] then return 0 end
return redis.call('DEL', KEYS[1])
"#;

/// Atomically count live connections, replacing this node's count only on admission.
///
/// - `KEYS[1]` is the per-app connections hash.
/// - `ARGV[1..=3]` are the node ID, proposed count and limit (negative for unlimited).
/// - `ARGV[4]` selects read (0) or set (1). `ARGV[5]` is the node stats key prefix.
pub const QUOTA_LUA: &str = r#"
local hash, node = KEYS[1], ARGV[1]
local proposed, limit = tonumber(ARGV[2]), tonumber(ARGV[3])
local writing, stats_prefix = ARGV[4] == '1', ARGV[5]

local fields = redis.call('HGETALL', hash)
local sum = writing and proposed or 0
for i = 1, #fields, 2 do
  local peer = fields[i]
  if peer ~= node and redis.call('EXISTS', stats_prefix .. peer) == 0 then
    redis.call('HDEL', hash, peer)
  elseif peer ~= node or not writing then
    sum = sum + tonumber(fields[i + 1])
  end
end

if writing then
  if limit >= 0 and sum > limit then return {0, sum} end
  redis.call('HSET', hash, node, proposed)
end
return {1, sum}
"#;
