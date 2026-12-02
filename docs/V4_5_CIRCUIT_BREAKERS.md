# SON V4.5 — Circuit Breakers & Retry Safety Model

**Implementation:** [`crates/son-runtime/src/circuit_breaker.rs`](file:///C:/AI/SON/crates/son-runtime/src/circuit_breaker.rs)

---

## 1. Bounded State Machine
- **`Closed`**: Normal traffic flows; consecutive failures tracked per component.
- **`Open`**: Trips automatically when `consecutive_failures >= failure_threshold`, on any `HalfOpen` failure, or immediately on `OperationErrorClass::requires_user_action()` (`Configuration`, `Authentication`, `MissingDependency`, `UserInterventionRequired`). Blocks callers cleanly until `cooldown_ms` elapses.
- **`HalfOpen`**: Permits up to `half_open_max_probes` verification calls after cooldown; a single success resets the breaker cleanly to `Closed`.

## 2. Default Per-Component Configuration (`CircuitBreakerRegistry::new`)

| Component | Failure Threshold | Cooldown | Half-Open Probes |
|---|---:|---:|---:|
| `ollama` | `3` | `15,000 ms` | `2` |
| `mcp` | `3` | `20,000 ms` | `1` |
| `browser` | `3` | `10,000 ms` | `2` |
| `vision_model` | `2` | `30,000 ms` | `1` |
| `optional_services` | `4` | `25,000 ms` | `2` |

## 3. Idempotency & Retry Classification (`classify_operation_safety`)
- **`SafeToRetry`**: `OperationErrorClass::Transient` when `is_idempotent == true`
- **`RetryAfterVerification`**: `ProcessTerminated` / `ResourceExhaustion` when `is_idempotent == true`
- **`NeverRetryAutomatically`**: `Permanent`, OR any failure when `is_idempotent == false` (protects transactional SQLite writes, approvals, and external side effects)
- **`RequiresUserIntervention`**: `Configuration`, `Authentication`, `MissingDependency`, `UserInterventionRequired`
