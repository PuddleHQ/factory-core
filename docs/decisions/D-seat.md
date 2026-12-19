# D-seat — The Team-seat question

## Status

**Subscription kept, as an accepted risk** (confirmed 2026-12-19, round 10).
The terms say subscription OAuth is "designed to support ordinary use of Claude
Code" and that services built on it "should use API key authentication"
(verified, Claude Code docs: legal-and-compliance, 2026-12-19). The user chose
to stay on the subscription; the 5 h / 7 d pacing design stays. The Fable risk
ranking puts unattended `claude -p` on a subscription first (judgment,
[04-strategy.md](../04-strategy.md#complexity-and-risks)). Earlier status:
deferred — less binding if not pinned to claude/subscription.

## Context

The Team-seat question (U-1 in the old proposal,
`puddle-workspace/docs/research/2026-11-orchestrator-application.md`). Local
`claude -p` is validated on the Team seat ([§2 flow 5 note](D-rt-agent-runtime.md#note-on-flow-5--agent-runtimes)).

## Options

None recorded.

## Recommendation

None; the user decided (round 10). See [02-constraints.md — Auth and terms](../02-constraints.md#auth-and-terms).

## Consequences

Depends on [D-rt](D-rt-agent-runtime.md): the more runtimes the core supports, the
less this binds.
