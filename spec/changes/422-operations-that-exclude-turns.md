- Added: PND-018 and the operation mark `excludesTurns`: an operation so marked is not
  dispatched while a turn is in progress on an Agent that works on its target, and no such
  turn is dispatched while it is; each held request reports unavailable, never queued, and a
  dispatched turn is never stopped (DEC-120).
- Added: `turn-exclusion.v1`, what held a request under PND-018, and the definitions `turn`
  and `works on` (DEC-120).
- Changed: CTR-002, `operation-spec.v1`, `diagnostic.v1`, PND-005 and PND-016, for PND-018
  (DEC-120).
