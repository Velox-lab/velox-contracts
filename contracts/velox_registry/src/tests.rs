use crate::{ScheduleEntry, StreamEntry, VeloxRegistry, VeloxRegistryClient};
use soroban_sdk::{testutils::Address as _, Address, Env};

fn create_env() -> Env {
    Env::default()
}

/// Deploys the registry with a generated admin and a generated factory set.
fn register_contract(env: &Env) -> Address {
    let contract_id = env.register(VeloxRegistry, (Address::generate(env),));
    env.mock_all_auths();
    VeloxRegistryClient::new(env, &contract_id).set_factory(&Address::generate(env));
    contract_id
}

fn sample_stream_entry(env: &Env) -> StreamEntry {
    StreamEntry {
        stream_id: Address::generate(env),
        sender: Address::generate(env),
        recipient: Address::generate(env),
        registered_at: 1000,
    }
}

// ── access control ───────────────────────────────────────────────────────

#[test]
fn set_factory_stores_factory_address() {
    let env = create_env();
    let contract_id = env.register(VeloxRegistry, (Address::generate(&env),));
    let client = VeloxRegistryClient::new(&env, &contract_id);
    let factory = Address::generate(&env);

    assert_eq!(client.get_factory(), None);
    env.mock_all_auths();
    client.set_factory(&factory);

    assert_eq!(client.get_factory(), Some(factory));
}

#[test]
#[should_panic]
fn set_factory_panics_without_admin_auth() {
    let env = create_env();
    let contract_id = env.register(VeloxRegistry, (Address::generate(&env),));
    let client = VeloxRegistryClient::new(&env, &contract_id);

    // No auths mocked: the admin has not signed
    client.set_factory(&Address::generate(&env));
}

#[test]
#[should_panic(expected = "factory not set")]
fn register_stream_panics_when_factory_not_set() {
    let env = create_env();
    let contract_id = env.register(VeloxRegistry, (Address::generate(&env),));
    let client = VeloxRegistryClient::new(&env, &contract_id);

    env.mock_all_auths();
    client.register_stream(&sample_stream_entry(&env));
}

#[test]
#[should_panic]
fn register_stream_panics_without_factory_auth() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    // Clear mocked auths: an arbitrary caller cannot write entries
    env.set_auths(&[]);
    client.register_stream(&sample_stream_entry(&env));
}

// ── register_stream ──────────────────────────────────────────────────────

#[test]
fn register_stream_stores_entry() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let stream_id = Address::generate(&env);

    let entry = StreamEntry {
        stream_id: stream_id.clone(),
        sender: sender.clone(),
        recipient: recipient.clone(),
        registered_at: 1000,
    };

    env.mock_all_auths();
    client.register_stream(&entry);

    let stored = client.get_stream(&stream_id).unwrap();
    assert_eq!(stored.sender, sender);
    assert_eq!(stored.recipient, recipient);
}

#[test]
fn register_stream_appears_in_get_all_streams() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let entry = StreamEntry {
        stream_id: Address::generate(&env),
        sender: Address::generate(&env),
        recipient: Address::generate(&env),
        registered_at: 1000,
    };

    env.mock_all_auths();
    client.register_stream(&entry);

    let all = client.get_all_streams();
    assert_eq!(all.len(), 1);
}

#[test]
fn multiple_streams_are_all_stored() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    env.mock_all_auths();

    for _ in 0..3 {
        let entry = StreamEntry {
            stream_id: Address::generate(&env),
            sender: Address::generate(&env),
            recipient: Address::generate(&env),
            registered_at: 1000,
        };
        client.register_stream(&entry);
    }

    assert_eq!(client.get_all_streams().len(), 3);
}

// ── list_streams_by_sender / list_streams_by_recipient ───────────────────

#[test]
fn list_streams_by_sender_returns_only_matching_streams() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let sender_a = Address::generate(&env);
    let sender_b = Address::generate(&env);

    env.mock_all_auths();

    client.register_stream(&StreamEntry {
        stream_id: Address::generate(&env),
        sender: sender_a.clone(),
        recipient: Address::generate(&env),
        registered_at: 1000,
    });
    client.register_stream(&StreamEntry {
        stream_id: Address::generate(&env),
        sender: sender_b.clone(),
        recipient: Address::generate(&env),
        registered_at: 1000,
    });
    client.register_stream(&StreamEntry {
        stream_id: Address::generate(&env),
        sender: sender_a.clone(),
        recipient: Address::generate(&env),
        registered_at: 1000,
    });

    let result = client.list_streams_by_sender(&sender_a);
    assert_eq!(result.len(), 2);
}

#[test]
fn list_streams_by_sender_returns_empty_for_unknown_sender() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let unknown = Address::generate(&env);
    let result = client.list_streams_by_sender(&unknown);
    assert_eq!(result.len(), 0);
}

#[test]
fn list_streams_by_recipient_returns_only_matching_streams() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let recipient_a = Address::generate(&env);

    env.mock_all_auths();

    client.register_stream(&StreamEntry {
        stream_id: Address::generate(&env),
        sender: Address::generate(&env),
        recipient: recipient_a.clone(),
        registered_at: 1000,
    });
    client.register_stream(&StreamEntry {
        stream_id: Address::generate(&env),
        sender: Address::generate(&env),
        recipient: Address::generate(&env),
        registered_at: 1000,
    });

    let result = client.list_streams_by_recipient(&recipient_a);
    assert_eq!(result.len(), 1);
}

// ── list_schedules_by_sender / list_schedules_by_recipient ───────────────

#[test]
fn list_schedules_by_sender_returns_only_matching_schedules() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let sender_a = Address::generate(&env);
    let sender_b = Address::generate(&env);

    env.mock_all_auths();

    client.register_schedule(&ScheduleEntry {
        schedule_id: Address::generate(&env),
        sender: sender_a.clone(),
        recipient: Address::generate(&env),
        registered_at: 2000,
    });
    client.register_schedule(&ScheduleEntry {
        schedule_id: Address::generate(&env),
        sender: sender_b.clone(),
        recipient: Address::generate(&env),
        registered_at: 2000,
    });
    client.register_schedule(&ScheduleEntry {
        schedule_id: Address::generate(&env),
        sender: sender_a.clone(),
        recipient: Address::generate(&env),
        registered_at: 2000,
    });

    let result = client.list_schedules_by_sender(&sender_a);
    assert_eq!(result.len(), 2);
}

#[test]
fn list_schedules_by_sender_returns_empty_for_unknown_sender() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let unknown = Address::generate(&env);
    let result = client.list_schedules_by_sender(&unknown);
    assert_eq!(result.len(), 0);
}

#[test]
fn list_schedules_by_recipient_returns_only_matching_schedules() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let recipient_a = Address::generate(&env);

    env.mock_all_auths();

    client.register_schedule(&ScheduleEntry {
        schedule_id: Address::generate(&env),
        sender: Address::generate(&env),
        recipient: recipient_a.clone(),
        registered_at: 2000,
    });
    client.register_schedule(&ScheduleEntry {
        schedule_id: Address::generate(&env),
        sender: Address::generate(&env),
        recipient: Address::generate(&env),
        registered_at: 2000,
    });

    let result = client.list_schedules_by_recipient(&recipient_a);
    assert_eq!(result.len(), 1);
}

#[test]
fn register_schedule_stores_entry() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let sender = Address::generate(&env);
    let recipient = Address::generate(&env);
    let schedule_id = Address::generate(&env);

    let entry = ScheduleEntry {
        schedule_id: schedule_id.clone(),
        sender: sender.clone(),
        recipient: recipient.clone(),
        registered_at: 2000,
    };

    env.mock_all_auths();
    client.register_schedule(&entry);

    let stored = client.get_schedule(&schedule_id).unwrap();
    assert_eq!(stored.sender, sender);
    assert_eq!(stored.recipient, recipient);
}

#[test]
fn get_stream_returns_none_for_unknown_id() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let unknown = Address::generate(&env);
    assert!(client.get_stream(&unknown).is_none());
}

#[test]
fn get_schedule_returns_none_for_unknown_id() {
    let env = create_env();
    let contract_id = register_contract(&env);
    let client = VeloxRegistryClient::new(&env, &contract_id);

    let unknown = Address::generate(&env);
    assert!(client.get_schedule(&unknown).is_none());
}
