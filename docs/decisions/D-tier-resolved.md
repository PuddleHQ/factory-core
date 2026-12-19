# D-tier — Tier → concrete model mapping

## Status

Resolved (2026-12-13).

## Context

Tier → concrete model mapping; four tiers fixed ([§1.10](../05-glossary.md#110-model_tier)): `mechanical`,
`standard`, `complex`, `frontier` (review round 1, 2026-12-13: top is Fable, not
Opus).

## Options

None recorded.

## Recommendation

Mapping is user-managed runtime config that evolves over the factory's life;
Fable is an Anthropic tier above Opus (confirmed 2026-12-13, review round 2).

## Consequences

- The core never hardcodes a model; the user maps each tier to a concrete model
  per runtime ([§1.10](../05-glossary.md#110-model_tier); [D-rt](D-rt-agent-runtime.md)).
- The fixed job-kind → tier map stays in code and is owned by the core (verified,
  J5); its per-kind values are re-measured in flow 5 ([§1.10](../05-glossary.md#110-model_tier);
  [judgment register](../07-open-questions.md#judgment-register)). The adapter only maps tier → concrete model from user
  config, and the core counts turns/tokens from the runtime stream
  ([D-rt](D-rt-agent-runtime.md)).
