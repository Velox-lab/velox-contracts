use crate::{
    Error, PaymentExecuted, RecurringPayment, RecurringPaymentClient, ScheduleCancelled,
    ScheduleCompleted, ScheduleCreated, ScheduleKey, ScheduleStatus, TTL_EXTEND_TO,
};
use soroban_sdk::{
    testutils::{storage::Persistent as _, Address as _, Events as _, Ledger},
    token::{StellarAssetClient, TokenClient},
    Address, Env, Event,
};

// ── Helpers ───────────────────────────────────────────────────────────────

fn create_env() -> Env {
    Env::default()
}

fn register_contract(env: &Env) -> Address {
    env.register(RecurringPayment, ())
}

/// Deploys a test token and mints `amount` to `holder`. Returns the token address.
fn create_funded_token(env: &Env, holder: &Address, amount: i128) -> Address {
    let admin = Address::generate(env);
    let token = env.register_stellar_asset_contract_v2(admin).address();
    env.mock_all_auths();
    StellarAssetClient::new(env, &token).mint(holder, &amount);
    token
}

/// Sets up a weekly schedule: 100 tokens every 604800 seconds (7 days).
/// The sender is minted 10_000 tokens so multiple payments can execute.
fn setup_schedule(env: &Env, client: &RecurringPaymentClient) -> (Address, Address, Address) {
    let sender = Address::generate(env);
    let recipient = Address::generate(env);
    let token = create_funded_token(env, &sender, 10_000);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1_000_000);

    client.initialize(
        &sender,
        &recipient,
        &token,
        &100_i128,      // amount per interval
        &604_800_u64,   // interval: 7 days in seconds
        &1_604_800_u64, // first payment in ~7 days
        &0_u32,         // unlimited payments
    );

    // Sender allows the schedule to pull up to 1_000 tokens (10 payments)
    let expiration_ledger = env.ledger().sequence() + 100_000;
    TokenClient::new(env, &token).approve(&sender, &client.address, &1_000, &expiration_ledger);

    (sender, recipient, token)
}

// ── initialize ────────────────────────────────────────────────────────────

#[test]
fn initialize_sets_schedule_to_active() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    assert_eq!(client.get_schedule_status(), ScheduleStatus::Active);
}

#[test]
fn initialize_stores_correct_amount() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    assert_eq!(client.get_amount(), 100_i128);
}

#[test]
fn initialize_stores_correct_interval() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    assert_eq!(client.get_interval(), 604_800_u64);
}

#[test]
#[should_panic(expected = "Error(Contract, #2)")]
fn initialize_panics_when_amount_is_zero() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let token = Address::generate(&env);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1_000_000);
    client.initialize(
        &sender,
        &recipient,
        &token,
        &0,
        &604_800_u64,
        &1_604_800_u64,
        &0_u32,
    );
}

#[test]
#[should_panic(expected = "Error(Contract, #3)")]
fn initialize_panics_when_interval_is_zero() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let token = Address::generate(&env);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1_000_000);
    client.initialize(
        &sender,
        &recipient,
        &token,
        &100,
        &0_u64,
        &1_604_800_u64,
        &0_u32,
    );
}

#[test]
fn initialize_returns_typed_error_when_amount_is_zero() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let token = Address::generate(&env);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1_000_000);
    let result = client.try_initialize(
        &sender,
        &recipient,
        &token,
        &0,
        &604_800_u64,
        &1_604_800_u64,
        &0_u32,
    );

    assert_eq!(result, Err(Ok(Error::AmountMustBePositive)));
}

#[test]
fn initialize_returns_typed_error_when_first_payment_is_in_the_past() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let token = Address::generate(&env);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1_000_000);
    let result = client.try_initialize(
        &sender,
        &recipient,
        &token,
        &100,
        &604_800_u64,
        &999_999_u64,
        &0_u32,
    );

    assert_eq!(result, Err(Ok(Error::FirstPaymentInPast)));
}

// ── execute_payment ───────────────────────────────────────────────────────

#[test]
fn execute_payment_advances_next_payment_time() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    // Move time to when first payment is due
    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    env.mock_all_auths();
    client.execute_payment();

    // Next payment should be one interval later
    assert_eq!(client.get_next_payment_time(), 1_604_800_u64 + 604_800_u64);
}

#[test]
fn execute_payment_called_late_advances_by_one_interval_not_to_now() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    // Call 3 intervals late instead of right on time.
    env.ledger()
        .with_mut(|li| li.timestamp = 1_604_800 + 3 * 604_800);
    env.mock_all_auths();
    client.execute_payment();

    // next_payment_time advances by exactly one interval from its old value,
    // not resynced to `now` — so it lands in the past and the schedule is
    // immediately due again rather than skipping the missed intervals.
    assert_eq!(client.get_next_payment_time(), 1_604_800_u64 + 604_800_u64);

    let now = env.ledger().timestamp();
    assert!(client.get_next_payment_time() <= now);

    // Confirms it: the very next call succeeds without advancing the clock further.
    client.execute_payment();
    assert_eq!(
        client.get_next_payment_time(),
        1_604_800_u64 + 2 * 604_800_u64
    );
}

#[test]
#[should_panic(expected = "Error(Contract, #1)")]
fn initialize_panics_when_called_twice() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    // An attacker tries to overwrite the schedule with themselves as recipient
    let attacker = Address::generate(&env);
    client.initialize(
        &attacker,
        &attacker,
        &Address::generate(&env),
        &1,
        &1_u64,
        &1_604_800_u64,
        &0_u32,
    );
}

#[test]
fn execute_payment_transfers_amount_without_sender_signature() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let (sender, recipient, token) = setup_schedule(&env, &client);
    let token_client = TokenClient::new(&env, &token);

    // Clear all mocked auths: execute_payment must succeed with no signatures at all
    env.set_auths(&[]);
    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    client.execute_payment();

    assert_eq!(token_client.balance(&recipient), 100);
    assert_eq!(token_client.balance(&sender), 9_900);
    assert_eq!(token_client.allowance(&sender, &contract_id), 900);
}

#[test]
#[should_panic]
fn execute_payment_panics_when_allowance_is_exhausted() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let (sender, _recipient, token) = setup_schedule(&env, &client);

    // Sender revokes the allowance
    let expiration_ledger = env.ledger().sequence() + 100_000;
    TokenClient::new(&env, &token).approve(&sender, &contract_id, &0, &expiration_ledger);

    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    client.execute_payment();
}

#[test]
#[should_panic(expected = "Error(Contract, #6)")]
fn execute_payment_panics_before_due_time() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    // Try to execute before the first payment is due
    env.ledger().with_mut(|li| li.timestamp = 1_000_001);
    env.mock_all_auths();
    client.execute_payment();
}

#[test]
fn execute_payment_returns_typed_error_before_due_time() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    env.ledger().with_mut(|li| li.timestamp = 1_000_001);
    env.mock_all_auths();
    let result = client.try_execute_payment();

    assert_eq!(result, Err(Ok(Error::PaymentNotDue)));
}

// ── get_schedule_info ─────────────────────────────────────────────────────

#[test]
fn get_schedule_info_returns_all_fields_correctly() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let (sender, recipient, token) = setup_schedule(&env, &client);

    let info = client.get_schedule_info();
    assert_eq!(info.sender, sender);
    assert_eq!(info.recipient, recipient);
    assert_eq!(info.token, token);
    assert_eq!(info.amount, 100_i128);
    assert_eq!(info.interval, 604_800_u64);
    assert_eq!(info.next_payment_time, 1_604_800_u64);
    assert_eq!(info.total_payments, 0_u32);
    assert_eq!(info.payments_made, 0_u32);
}

#[test]
fn get_schedule_info_reflects_cancelled_status_after_cancel() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    env.mock_all_auths();
    client.cancel();

    let info = client.get_schedule_info();
    assert_eq!(info.status, ScheduleStatus::Cancelled);
}

// ── cancel ────────────────────────────────────────────────────────────────

#[test]
fn cancel_sets_status_to_cancelled() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    env.mock_all_auths();
    client.cancel();

    assert_eq!(client.get_schedule_status(), ScheduleStatus::Cancelled);
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn cancel_panics_on_already_cancelled_schedule() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    env.mock_all_auths();
    client.cancel();
    client.cancel(); // second cancel should panic
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn execute_payment_panics_on_cancelled_schedule() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    env.mock_all_auths();
    client.cancel();

    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    client.execute_payment(); // should panic — schedule cancelled
}

// ── checked arithmetic ────────────────────────────────────────────────────

#[test]
#[should_panic(expected = "Error(Contract, #7)")]
fn execute_payment_panics_when_next_payment_time_overflows() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let token = create_funded_token(&env, &sender, 10_000);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1000);
    client.initialize(
        &sender,
        &recipient,
        &token,
        &100_i128,
        &u64::MAX,       // interval
        &(u64::MAX - 5), // first_payment_time
        &0_u32,
    );

    let expiration_ledger = env.ledger().sequence() + 100_000;
    TokenClient::new(&env, &token).approve(&sender, &contract_id, &1_000, &expiration_ledger);

    // now >= next_payment_time, so the payment is due; next_payment_time + interval
    // (u64::MAX - 5) + u64::MAX overflows u64.
    env.ledger().with_mut(|li| li.timestamp = u64::MAX - 5);
    client.execute_payment();
}

// ── payment cap / completion ─────────────────────────────────────────────

/// Sets up a schedule capped at `total_payments` payments of 100 tokens
/// every 604800 seconds, starting at `1_604_800`. Mints enough tokens and
/// approves enough allowance to cover every capped payment.
fn setup_capped_schedule(
    env: &Env,
    client: &RecurringPaymentClient,
    total_payments: u32,
) -> (Address, Address, Address) {
    let sender = Address::generate(env);
    let recipient = Address::generate(env);
    let token = create_funded_token(env, &sender, 10_000);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1_000_000);

    client.initialize(
        &sender,
        &recipient,
        &token,
        &100_i128,
        &604_800_u64,
        &1_604_800_u64,
        &total_payments,
    );

    let expiration_ledger = env.ledger().sequence() + 100_000;
    TokenClient::new(env, &token).approve(&sender, &client.address, &1_000, &expiration_ledger);

    (sender, recipient, token)
}

#[test]
fn execute_payment_stays_active_below_the_cap() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_capped_schedule(&env, &client, 2);

    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    client.execute_payment();

    assert_eq!(client.get_payments_made(), 1_u32);
    assert_eq!(client.get_schedule_status(), ScheduleStatus::Active);
}

#[test]
fn execute_payment_completes_schedule_on_final_payment() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_capped_schedule(&env, &client, 2);

    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    client.execute_payment();
    env.ledger()
        .with_mut(|li| li.timestamp = 1_604_800 + 604_800);
    client.execute_payment();

    assert_eq!(client.get_payments_made(), 2_u32);
    assert_eq!(client.get_total_payments(), 2_u32);
    assert_eq!(client.get_schedule_status(), ScheduleStatus::Completed);
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn execute_payment_panics_on_completed_schedule() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_capped_schedule(&env, &client, 1);

    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    client.execute_payment(); // completes the schedule

    env.ledger()
        .with_mut(|li| li.timestamp = 1_604_800 + 604_800);
    client.execute_payment(); // should panic — schedule already completed
}

#[test]
fn execute_payment_emits_schedule_completed_event_on_final_payment() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let (sender, _, _) = setup_capped_schedule(&env, &client, 1);

    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    client.execute_payment();

    let expected = ScheduleCompleted {
        sender,
        payments_made: 1,
    };
    assert_eq!(
        last_event(&env, &contract_id),
        expected.to_xdr(&env, &contract_id)
    );
}

// ── events ────────────────────────────────────────────────────────────────

/// The most recently published event from this contract specifically, ignoring
/// any events the token contract published in between (e.g. setup_schedule's
/// mint/approve calls happen on the token, not on the schedule contract).
fn last_event(env: &Env, contract_id: &Address) -> soroban_sdk::xdr::ContractEvent {
    env.events()
        .all()
        .filter_by_contract(contract_id)
        .events()
        .last()
        .unwrap()
        .clone()
}

#[test]
fn initialize_emits_schedule_created_event() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let token = Address::generate(&env);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1_000_000);
    client.initialize(
        &sender,
        &recipient,
        &token,
        &100_i128,
        &604_800_u64,
        &1_604_800_u64,
        &0_u32,
    );

    let expected = ScheduleCreated {
        sender: sender.clone(),
        recipient: recipient.clone(),
        token: token.clone(),
        amount: 100,
        interval: 604_800,
        first_payment_time: 1_604_800,
    };
    assert_eq!(
        last_event(&env, &contract_id),
        expected.to_xdr(&env, &contract_id)
    );
}

#[test]
fn execute_payment_emits_payment_executed_event() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let (_, recipient, _) = setup_schedule(&env, &client);

    env.ledger().with_mut(|li| li.timestamp = 1_604_800);
    client.execute_payment();

    let expected = PaymentExecuted {
        recipient: recipient.clone(),
        amount: 100,
    };
    assert_eq!(
        last_event(&env, &contract_id),
        expected.to_xdr(&env, &contract_id)
    );
}

#[test]
fn cancel_emits_schedule_cancelled_event() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    let (sender, _, _) = setup_schedule(&env, &client);

    env.mock_all_auths();
    client.cancel();

    let expected = ScheduleCancelled {
        sender: sender.clone(),
    };
    assert_eq!(
        last_event(&env, &contract_id),
        expected.to_xdr(&env, &contract_id)
    );
}

// ── storage TTL ─────────────────────────────────────────────────────────────

#[test]
fn execute_payment_extends_storage_ttl() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = RecurringPaymentClient::new(&env, &contract_id);

    setup_schedule(&env, &client);

    // Simulate time passing: advance the ledger sequence far enough that,
    // without a bump, the entry would be left with far less TTL than our
    // threshold (well below it, so the next call is guaranteed to bump).
    env.ledger().with_mut(|li| {
        li.sequence_number = 2000;
        li.timestamp = 1_604_800;
    });
    client.execute_payment();

    let ttl = env.as_contract(&contract_id, || {
        env.storage().persistent().get_ttl(&ScheduleKey::Status)
    });
    assert_eq!(ttl, TTL_EXTEND_TO);
}
