//! Property-based tests for PaymentStream balance accounting (issue #42).
//!
//! The fixed-scenario tests in tests.rs cover specific numbers; these generate
//! random rates, durations, funding amounts and action sequences to catch
//! arithmetic edge cases the fixed scenarios wouldn't think to try.

use crate::{PaymentStream, PaymentStreamClient, StreamStatus};
use proptest::prelude::*;
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    token, Address, Env,
};

fn register_contract(env: &Env) -> Address {
    env.register(PaymentStream, ())
}

/// Deploys a test token and mints `amount` to `holder`. Returns the token address.
fn create_funded_token(env: &Env, holder: &Address, amount: i128) -> Address {
    let admin = Address::generate(env);
    let token = env.register_stellar_asset_contract_v2(admin).address();
    env.mock_all_auths();
    token::StellarAssetClient::new(env, &token).mint(holder, &amount);
    token
}

/// A randomly generated, always-valid set of stream parameters.
#[derive(Clone, Debug)]
struct StreamParams {
    rate_per_second: i128,
    duration: u64,
    total_funded: i128,
}

fn stream_params() -> impl Strategy<Value = StreamParams> {
    // proptest has no built-in Strategy for i128/u128 ranges, so generate as
    // i64/u64 (realistic token amounts and durations fit comfortably) and
    // widen afterward.
    (1_i64..=1_000_000, 1_u64..=1_000_000, 1_i64..=1_000_000_000).prop_map(
        |(rate_per_second, duration, total_funded)| StreamParams {
            rate_per_second: rate_per_second as i128,
            duration,
            total_funded: total_funded as i128,
        },
    )
}

/// Deploys a stream with the given params, funding the sender with exactly
/// `total_funded` so there is nothing left over to mask an accounting bug.
fn setup(
    env: &Env,
    params: &StreamParams,
) -> (PaymentStreamClient<'static>, Address, Address, Address) {
    let contract_id = register_contract(env);
    let client = PaymentStreamClient::new(env, &contract_id);

    let sender = Address::generate(env);
    let recipient = Address::generate(env);
    let token = create_funded_token(env, &sender, params.total_funded);

    env.mock_all_auths();
    env.ledger().with_mut(|li| li.timestamp = 1000);

    client.initialize(
        &sender,
        &recipient,
        &token,
        &params.rate_per_second,
        &1000_u64,
        &(1000_u64 + params.duration),
        &params.total_funded,
    );

    (client, sender, recipient, token)
}

proptest! {
    // Each case deploys a fresh Soroban env, token contract and stream — far
    // more expensive than a typical property test — so the default 256 cases
    // per property would make this file alone take minutes in CI.
    #![proptest_config(ProptestConfig::with_cases(32))]

    /// Invariant: total withdrawn by the recipient never exceeds total funded,
    /// no matter how far past end_time we are or how many withdraws happen.
    #[test]
    fn total_withdrawn_never_exceeds_total_funded(
        params in stream_params(),
        elapsed_fractions in prop::collection::vec(0.0_f64..=2.0, 1..5),
    ) {
        let env = Env::default();
        let (client, _sender, _recipient, _token) = setup(&env, &params);

        for fraction in elapsed_fractions {
            let elapsed = (params.duration as f64 * fraction) as u64;
            env.ledger().with_mut(|li| li.timestamp = 1000 + elapsed);

            if client.get_claimable_balance() > 0 {
                client.withdraw();
            }

            let total_withdrawn = client.get_total_withdrawn();
            prop_assert!(total_withdrawn <= params.total_funded);
            prop_assert!(total_withdrawn >= 0);
        }
    }

    /// Invariant: claimable balance never decreases while the stream stays
    /// Active and nothing withdraws from it — time only moves it forward.
    #[test]
    fn claimable_balance_never_decreases_without_a_withdraw(
        params in stream_params(),
        mut elapsed_fractions in prop::collection::vec(0.0_f64..=1.5, 2..6),
    ) {
        let env = Env::default();
        let (client, _sender, _recipient, _token) = setup(&env, &params);

        elapsed_fractions.sort_by(|a, b| a.partial_cmp(b).unwrap());

        let mut previous = client.get_claimable_balance();
        for fraction in elapsed_fractions {
            let elapsed = (params.duration as f64 * fraction) as u64;
            env.ledger().with_mut(|li| li.timestamp = 1000 + elapsed);

            let current = client.get_claimable_balance();
            prop_assert!(current >= previous);
            previous = current;
        }
    }

    /// Invariant: after cancel, everything the recipient ever received (every
    /// withdraw plus cancel's own payout of the remaining earned balance) plus
    /// whatever cancel refunds to the sender adds up to exactly total_funded —
    /// nothing created, nothing destroyed, nothing stuck in the contract.
    #[test]
    fn cancel_conserves_total_funded_between_recipient_and_sender(
        params in stream_params(),
        withdraw_fraction in 0.0_f64..=1.2,
        cancel_fraction in 0.0_f64..=2.0,
    ) {
        let env = Env::default();
        let (client, sender, recipient, token) = setup(&env, &params);
        let token_client = token::Client::new(&env, &token);

        let recipient_balance_before = token_client.balance(&recipient);

        let withdraw_elapsed = (params.duration as f64 * withdraw_fraction) as u64;
        env.ledger().with_mut(|li| li.timestamp = 1000 + withdraw_elapsed);
        if client.get_claimable_balance() > 0 {
            client.withdraw();
        }

        let sender_balance_before_cancel = token_client.balance(&sender);

        // A withdraw that exhausts total_funded once we're past end_time already
        // auto-completes the stream (mark_completed_if_finished), and cancel()
        // on a non-Active stream correctly rejects with StreamNotActive — that's
        // not a bug to catch, just a terminal state this property doesn't apply
        // to. Everything was already paid out by the withdraw above, so the
        // conservation invariant holds without calling cancel at all.
        if client.get_stream_status() == StreamStatus::Active {
            let cancel_elapsed = (params.duration as f64 * cancel_fraction) as u64;
            env.ledger()
                .with_mut(|li| li.timestamp = 1000 + cancel_elapsed.max(withdraw_elapsed));
            client.cancel();
        }

        let recipient_total_payout = token_client.balance(&recipient) - recipient_balance_before;
        let sender_refund = token_client.balance(&sender) - sender_balance_before_cancel;
        let contract_balance_remaining = token_client.balance(&client.address);

        prop_assert_eq!(recipient_total_payout + sender_refund, params.total_funded);
        prop_assert_eq!(contract_balance_remaining, 0);
    }
}
