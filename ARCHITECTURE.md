# Architecture — velox-contracts

This document describes the architectural design of the `velox-contracts` repository: the on-chain layer of the Velox protocol built with Soroban on the Stellar network.

---

## Overview

`velox-contracts` is a collection of composable Soroban smart contracts. Each contract has a single, well-defined responsibility. They communicate through explicit function calls and shared data types — never through shared mutable state.

The design follows a **factory + instance** pattern:
- A factory contract creates and tracks individual stream/schedule instances
- Each instance is an isolated contract with its own storage and lifecycle
- A registry contract provides discoverability across all instances

---

## System Context

```
┌─────────────────────────────────────────────────────────────┐
│                        Stellar Network                       │
│                                                             │
│   External Callers          Velox Contracts                 │
│   ─────────────────         ────────────────                │
│                                                             │
│   User Wallet    ─────────▶  StreamFactory                  │
│   velox-scheduler ────────▶  RecurringPayment               │
│   velox-frontend  ────────▶  PaymentStream (per instance)   │
│                             VeloxRegistry                   │
│                                                             │
└─────────────────────────────────────────────────────────────┘
```

---

## Contract Map

```
velox-contracts/
│
├── StreamFactory          # Entry point for creating streams
├── PaymentStream          # Per-stream instance (one per stream)
├── RecurringPayment       # Fixed-interval recurring payment schedules
└── VeloxRegistry          # On-chain index of all active streams/schedules
```

---

## Contract Responsibilities

### StreamFactory

**Responsibility:** Create and register new `PaymentStream` contract instances.

- Accepts stream parameters from the caller
- Deploys a new `PaymentStream` contract instance
- Registers the new stream in `VeloxRegistry`
- Returns the new stream's contract ID to the caller
- Does NOT manage stream state — that belongs to `PaymentStream`

```
Caller
  │
  ▼
StreamFactory.create_stream(sender, recipient, token, rate, start, end)
  │
  ├──▶ Deploy new PaymentStream instance
  │
  └──▶ VeloxRegistry.register_stream(stream_id, metadata)
```

---

### PaymentStream

**Responsibility:** Manage the full lifecycle of a single payment stream.

Each `PaymentStream` is an independent contract instance. It holds the streamed funds in escrow and releases them to the recipient based on elapsed time and the configured rate.

State machine:

```
                 create_stream()
                       │
                       ▼
                  [ Active ] ◀──────────────┐
                 /     │     \              │
         cancel()  withdraw()  pause_stream()
             │          │            │      │
             ▼          ▼            ▼      │
       [Cancelled] (partial or    [ Paused ]│
                       full)          │      │
                       │       resume_stream()
                end_time reached      │      │
                + balance = zero      └──────┘
                       │       (start_time and end_time both
                       ▼        shift forward by however long
                 [Completed]    the stream was paused)
```

Key invariants:
- `claimable_balance = rate * elapsed_seconds`
- `elapsed_seconds = min(now, end_time) - start_time`
- Withdrawals never exceed the total funded amount
- Only the recipient can call `withdraw()`
- Only the sender can call `cancel()`, `top_up()`, `pause_stream()` or `resume_stream()`
- While `Paused`, `elapsed_seconds` is frozen at the moment `pause_stream()` was
  called, so `claimable_balance` does not grow
- `withdraw()` and `top_up()` require `Active`; a paused stream must be
  resumed before either can be called. `cancel()` works from `Active` or
  `Paused`, since pausing is reversible and a sender shouldn't have to
  resume a stream just to reclaim its unstreamed funds

---

### RecurringPayment

**Responsibility:** Manage fixed-interval payment schedules (e.g., weekly payroll).

Unlike `PaymentStream` which streams continuously, `RecurringPayment` releases discrete payments at defined intervals. It does not trigger itself — the `velox-scheduler` calls `execute_payment()` at each interval.

Funds stay in the sender's account. After `initialize()`, the sender calls `approve()` on the token with the schedule contract as spender; each payment is pulled with `transfer_from`. The approved amount caps the schedule's total spend, and the sender can revoke it at any time.

```
Caller (velox-scheduler, or anyone)
  │
  ▼
RecurringPayment.execute_payment(schedule_id)
  │
  ├── Check: is schedule active?
  ├── Check: is payment due? (now >= next_payment_time)
  ├── Update next_payment_time += interval
  └── transfer_from(sender → recipient, amount) using the sender's allowance
```

---

### VeloxRegistry

**Responsibility:** Maintain an on-chain index of all streams and schedules for discoverability.

- Acts as a lookup table — does not hold funds or enforce payment logic
- Used by `velox-scheduler` to discover active schedules
- Used by `velox-frontend` to display streams for a given wallet
- Written to by `StreamFactory` and `RecurringPayment` on creation

```
StreamFactory ──▶ VeloxRegistry.register_stream()
StreamFactory ──▶ VeloxRegistry.register_schedule()

velox-scheduler ──▶ VeloxRegistry.get_all_active()
velox-frontend  ──▶ VeloxRegistry.list_streams_by_sender(address)
```

---

## Data Flow: Creating a Stream

```
1. User calls StreamFactory.create_stream(params)
2. StreamFactory validates inputs
3. StreamFactory deploys a new PaymentStream instance
4. StreamFactory calls VeloxRegistry.register_stream(id, metadata)
5. StreamFactory returns stream_id to caller
6. User's tokens are transferred into the PaymentStream escrow
```

## Data Flow: Withdrawing from a Stream

```
1. Recipient calls PaymentStream.withdraw()
2. Contract calculates claimable_balance based on elapsed time
3. Contract transfers claimable_balance to recipient
4. Contract updates internal accounting (last_withdrawn_at)
5. If end_time has passed and balance is zero → status = Completed
```

## Data Flow: Recurring Payment Execution

```
1. velox-scheduler polls VeloxRegistry.get_all_active()
2. Scheduler filters schedules where next_payment_time <= now
3. Scheduler calls RecurringPayment.execute_payment(schedule_id)
4. Contract verifies payment is due
5. Contract transfers amount to recipient
6. Contract updates next_payment_time
```

---

## Events

`PaymentStream` publishes a typed event (via `#[contractevent]`) from each function that changes state, so off-chain services and frontends can subscribe instead of polling:

| Function | Event | Topics | Data |
|----------|-------|--------|------|
| `initialize()` | `StreamCreated` | `sender`, `recipient` | `token`, `rate_per_second`, `start_time`, `end_time`, `total_funded` |
| `withdraw()` | `Withdrawn` | `recipient` | `amount` |
| `cancel()` | `StreamCancelled` | `sender` | — |
| `top_up()` | `ToppedUp` | `sender` | `amount` |

`pause_stream()` and `resume_stream()` do not yet emit events — tracked as follow-up work, not yet done.

`RecurringPayment` likewise publishes a typed event from each state-changing function:

| Function | Event | Topics | Data |
|----------|-------|--------|------|
| `initialize()` | `ScheduleCreated` | `sender`, `recipient` | `token`, `amount`, `interval`, `first_payment_time` |
| `execute_payment()` | `PaymentExecuted` | `recipient` | `amount` |
| `cancel()` | `ScheduleCancelled` | `sender` | — |

`StreamFactory` and `VeloxRegistry` emit no events at all yet; tracked as follow-up.

---

## Storage Design

Each contract uses Soroban's key-value storage. Storage keys are typed enums to prevent collision and improve readability.

### PaymentStream Storage Keys

| Key | Type | Description |
|-----|------|-------------|
| `Sender` | `Address` | Stream creator |
| `Recipient` | `Address` | Payment receiver |
| `Token` | `Address` | Token contract address |
| `RatePerSecond` | `i128` | Tokens released per second |
| `StartTime` | `u64` | Unix timestamp |
| `EndTime` | `u64` | Unix timestamp |
| `TotalFunded` | `i128` | Total tokens deposited |
| `TotalWithdrawn` | `i128` | Total tokens withdrawn |
| `Status` | `StreamStatus` | Active / Cancelled / Completed / Paused |
| `PausedAt` | `u64` | Unix timestamp of `pause_stream()`; only set while Paused |

### RecurringPayment Storage Keys

| Key | Type | Description |
|-----|------|-------------|
| `Sender` | `Address` | Schedule creator |
| `Recipient` | `Address` | Payment receiver |
| `Token` | `Address` | Token contract address |
| `Amount` | `i128` | Amount per interval |
| `Interval` | `u64` | Seconds between payments |
| `NextPaymentTime` | `u64` | Unix timestamp of next payment |
| `Status` | `ScheduleStatus` | Active / Cancelled / Completed |

### Storage TTL

Soroban persistent entries expire after a number of ledgers and become inaccessible past that point, so a long-running stream or schedule that nobody touches would eventually lose its state. `PaymentStream.withdraw()`/`top_up()` and `RecurringPayment.execute_payment()` each bump every storage key they own back up to ~30 days of remaining TTL whenever the current TTL drops below ~7 days (`TTL_THRESHOLD`/`TTL_EXTEND_TO` in each contract, assuming a 5-second ledger close time). A stream that's actively being withdrawn from, or a schedule that's actively executing, never expires as a side effect of that activity.

This doesn't cover every path: `pause_stream()`/`resume_stream()`/`cancel()` on PaymentStream and `cancel()` on RecurringPayment don't bump the TTL, and a stream or schedule that goes completely untouched for the full TTL window (no withdrawal, no top-up, no execution) still expires — the fix here is reactive to usage, not a standing guarantee. Tracked as follow-up, not silently assumed to be fully solved.

---

## Security Considerations

### Authorization
- All sensitive functions use `require_auth()` on the caller
- `withdraw()` — authorized to recipient only
- `cancel()` — authorized to sender only
- `execute_payment()` — permissionless; it can only move the fixed amount to the fixed recipient once per interval, within the sender's token allowance
- `initialize()` — can only be called once per contract; a second call returns `Error::AlreadyInitialized`
- `register_stream()` / `register_schedule()` on VeloxRegistry — authorized to the factory set by the registry admin via `set_factory()` only

### Errors
`PaymentStream` and `RecurringPayment` return a `#[contracterror] enum Error` from every function that can fail, instead of panicking with a string. A plain client call still panics on failure exactly as before — now with a numeric code (`Error(Contract, #N)`) instead of free text — and the generated `try_*` client methods let a caller match the exact error. `StreamFactory` and `VeloxRegistry` still use `assert!`/string panics; converting them is tracked as follow-up work, not yet done.

### Reentrancy
- Soroban's execution model prevents reentrancy at the protocol level
- Internal state is updated before any token transfers as an additional safeguard

### Integer Overflow
- All amount and timestamp arithmetic in `PaymentStream` and `RecurringPayment`
  uses `checked_add` / `checked_sub` / `checked_mul`. In a function that already
  returns `Result<(), Error>`, overflow returns `Error::ArithmeticOverflow`; in
  `PaymentStream::calculate_claimable_balance`, which stays infallible because
  both a mutating function and a view function call it, overflow panics with the
  same typed error instead via `panic_with_error!`.
- `StreamFactory`'s deploy nonce increment (`nonce + 1`) is not checked. Not
  worth it in practice — it would take over 10^19 deployments to overflow a
  `u64` — but it means the claim above does not (yet) cover every contract.
- Token amounts use `i128` to accommodate large values with precision

### Time Manipulation
- `start_time` and `end_time` are validated on creation (`start < end`, `start >= now`)
- Ledger timestamp is used as the time source — not caller-provided values

---

## Testing Strategy

All contracts follow strict Test-Driven Development:

1. **Unit tests** — each function tested in isolation with mocked dependencies
2. **Integration tests** — full flow tests (create → withdraw → cancel) on a local Soroban environment
3. **Edge case tests** — zero amounts, expired streams, double-withdraw attempts, unauthorized callers
4. **Property-based tests** — randomized inputs checking balance-accounting
   invariants hold regardless of the specific numbers (see
   `payment_stream/src/proptests.rs`)

Test files live alongside source files in `src/tests.rs` for each contract.

Target coverage: **100% of public functions**

---

## Dependency Graph

```
VeloxRegistry    (no dependencies on other Velox contracts)
PaymentStream    (no dependencies on other Velox contracts)
RecurringPayment (no dependencies on other Velox contracts)
StreamFactory    (depends on: PaymentStream, VeloxRegistry)
```

Contracts at the bottom have no Velox-internal dependencies — they can be deployed and tested independently. `StreamFactory` is the only contract with cross-contract dependencies.

---

## Deployment Order

```
1. Deploy VeloxRegistry (constructor arg: admin address)
2. Upload PaymentStream WASM (used as template; note its hash)
3. Upload RecurringPayment WASM (used as template; note its hash)
4. Deploy StreamFactory, then call initialize(admin, registry, stream_hash, schedule_hash)
5. Registry admin calls VeloxRegistry.set_factory(factory_address)
```

---

> Each contract does one thing. Each function does one thing. The system is predictable because each piece is understandable in isolation.
