use super::*;

const SID: SessionId = [42; 16];
const OWNER: AgentId = AgentId([1; 39]);
const VIEWER: AgentId = AgentId([2; 39]);
const MOD: AgentId = AgentId([3; 39]);
const OTHER: AgentId = AgentId([4; 39]);

fn setup() -> Session {
    let mut session = Session::new(SID, OWNER);
    assert!(session.apply_policy(1, &[MOD], &[]).unwrap().is_empty());
    session
}

fn admission(agent: AgentId) -> Admission {
    Admission {
        session: SID,
        policy_revision: 1,
        agent: Some(agent),
    }
}

fn connect(session: &mut Session, agent: AgentId) -> Connection {
    session.connect(admission(agent)).unwrap().connection
}

fn events(session: &mut Session, connection: Connection) -> Vec<Event> {
    match session.drain(connection).unwrap() {
        Delivery::Events(events) => events,
        Delivery::ResyncRequired => panic!("expected events"),
    }
}

fn synthetic_agent(id: u64) -> AgentId {
    let mut key = [9; 39];
    key[..8].copy_from_slice(&id.to_be_bytes());
    AgentId(key)
}

#[test]
fn requires_current_session_and_authenticated_identity() {
    let mut session = Session::new(SID, OWNER);
    assert_eq!(
        session.connect(admission(OWNER)).err(),
        Some(Error::StalePolicy)
    );
    session.apply_policy(1, &[], &[]).unwrap();

    assert_eq!(
        session
            .connect(Admission {
                agent: None,
                ..admission(VIEWER)
            })
            .err(),
        Some(Error::Unauthenticated),
    );
    assert_eq!(
        session
            .connect(Admission {
                session: [0; 16],
                ..admission(VIEWER)
            })
            .err(),
        Some(Error::WrongSession),
    );
    assert_eq!(
        session
            .connect(Admission {
                policy_revision: 0,
                ..admission(VIEWER)
            })
            .err(),
        Some(Error::StalePolicy),
    );
    let viewer = connect(&mut session, VIEWER);
    let mut other_session = Session::new([1; 16], OWNER);
    other_session.apply_policy(1, &[], &[]).unwrap();
    other_session
        .connect(Admission {
            session: [1; 16],
            ..admission(VIEWER)
        })
        .unwrap();
    assert_eq!(
        other_session.submit(viewer, 1, "wrong session handle", 0),
        Err(Error::InvalidConnection)
    );
    assert!(!other_session.disconnect(viewer));
    assert_eq!(session.submit(viewer, 1, "  example  ", 0), Ok(1));

    let events = events(&mut session, viewer);
    let [Event::Chat(message)] = events.as_slice() else {
        panic!("expected one chat event")
    };
    assert!(message.sender == VIEWER);
    assert_eq!(message.role, Role::Viewer);
    assert_eq!(&*message.body, "example");
}

#[test]
fn replay_and_rate_budget_survive_duplicate_connections_and_reconnect() {
    let mut session = setup();
    let first = connect(&mut session, VIEWER);
    let second = connect(&mut session, VIEWER);
    assert_eq!(session.submit(first, 1, "first", 0), Ok(1));
    assert_eq!(
        session.submit(second, 1, "duplicate", 0),
        Err(Error::InvalidSubmission { next: Some(2) }),
    );
    assert_eq!(
        session.submit(second, 4, "gap", 0),
        Err(Error::InvalidSubmission { next: Some(2) }),
    );
    assert_eq!(session.submit(second, 2, "second", 0), Ok(2));
    assert_eq!(session.submit(first, 3, "third", 0), Ok(3));
    assert!(session.disconnect(first));
    assert!(session.disconnect(second));
    let admitted = session.connect(admission(VIEWER)).unwrap();
    assert_eq!(admitted.next_submission, Some(4));
    assert_eq!(
        session.submit(first, 4, "old connection", 0),
        Err(Error::InvalidConnection)
    );
    assert_eq!(
        session.submit(admitted.connection, 4, "too soon", 1_499),
        Err(Error::RateLimited { retry_after_ms: 1 }),
    );
    assert_eq!(
        session.submit(admitted.connection, 4, "refilled", 1_500),
        Ok(4)
    );
}

#[test]
fn validates_chat_byte_line_and_control_bounds_without_consuming_sequence() {
    let mut session = setup();
    let viewer = connect(&mut session, VIEWER);
    for invalid in ["   ", "a\u{7}b", "\t hello", "a\nb\nc\nd", &"é".repeat(251)] {
        assert_eq!(
            session.submit(viewer, 1, invalid, 0),
            Err(Error::InvalidBody)
        );
    }
    assert_eq!(session.submit(viewer, 1, &"é".repeat(250), 0), Ok(1));
    assert_eq!(session.submit(viewer, 2, "a\nb\nc", 0), Ok(2));
}

#[test]
fn moderator_deletion_removes_queued_and_snapshot_content_and_emits_tombstone() {
    let mut session = setup();
    let owner = connect(&mut session, OWNER);
    let viewer = connect(&mut session, VIEWER);
    let moderator = connect(&mut session, MOD);
    let id = session.submit(viewer, 1, "will be deleted", 0).unwrap();

    assert_eq!(session.delete(viewer, id, 0), Err(Error::Forbidden));
    assert_eq!(session.live_ban(moderator, VIEWER), Err(Error::Forbidden));
    assert_eq!(
        session.timeout(moderator, OWNER, 1, 0),
        Err(Error::Forbidden)
    );
    assert_eq!(session.timeout(moderator, MOD, 1, 0), Err(Error::Forbidden));

    assert_eq!(session.delete(moderator, id, 0), Ok(()));
    assert_eq!(session.delete(owner, id, 0), Err(Error::MessageUnavailable));
    let queued = events(&mut session, viewer);
    assert!(
        matches!(&queued[..], [Event::Deleted { id: deleted, actor }] if *deleted == id && *actor == MOD)
    );
    assert!(session.snapshot(owner).unwrap().is_empty());
    assert!(
        session
            .connect(admission(OTHER))
            .unwrap()
            .history
            .is_empty()
    );
}

#[test]
fn timeout_expires_on_monotonic_clock_and_survives_reconnect() {
    let mut session = setup();
    let viewer = connect(&mut session, VIEWER);
    let moderator = connect(&mut session, MOD);
    assert_eq!(
        session.timeout(moderator, VIEWER, 0, 10),
        Err(Error::InvalidTimeout)
    );
    assert_eq!(
        session.timeout(moderator, VIEWER, 3_601, 10),
        Err(Error::InvalidTimeout)
    );
    session.timeout(moderator, VIEWER, 2, 10).unwrap();
    session.timeout(moderator, VIEWER, 1, 10).unwrap();
    session.disconnect(viewer);
    let viewer = connect(&mut session, VIEWER);
    assert_eq!(
        session.submit(viewer, 1, "still timed out", 2_009),
        Err(Error::TimedOut { until_ms: 2_010 }),
    );
    assert_eq!(
        session.submit(viewer, 1, "clock regressed", 2_008),
        Err(Error::ClockRegressed)
    );
    assert_eq!(session.submit(viewer, 1, "timeout expired", 2_010), Ok(1));
}

#[test]
fn bans_override_moderation_evict_live_connections_and_fence_stale_policy() {
    let mut session = setup();
    let broadcaster = connect(&mut session, OWNER);
    let moderator = connect(&mut session, MOD);
    let moderator_two = connect(&mut session, MOD);
    let viewer = connect(&mut session, VIEWER);
    let id = session.submit(viewer, 1, "hello", 0).unwrap();
    assert_eq!(
        session.apply_policy(2, &[MOD], &[MOD]).unwrap(),
        [moderator, moderator_two]
    );
    assert_eq!(
        session.delete(moderator, id, 0),
        Err(Error::InvalidConnection)
    );
    assert_eq!(
        session.connect(admission(MOD)).err(),
        Some(Error::StalePolicy)
    );
    assert_eq!(
        session
            .connect(Admission {
                policy_revision: 2,
                ..admission(MOD)
            })
            .err(),
        Some(Error::Banned),
    );
    assert_eq!(session.apply_policy(1, &[], &[]), Err(Error::StalePolicy));
    assert_eq!(session.live_ban(broadcaster, VIEWER).unwrap(), [viewer]);
    session.apply_policy(3, &[MOD], &[]).unwrap();
    assert_eq!(
        session
            .connect(Admission {
                policy_revision: 3,
                ..admission(VIEWER)
            })
            .err(),
        Some(Error::Banned),
    );
    assert!(
        session
            .connect(Admission {
                policy_revision: 3,
                ..admission(MOD)
            })
            .is_ok()
    );
}

#[test]
fn live_moderator_revocation_survives_a_durable_snapshot() {
    let mut session = setup();
    let owner = connect(&mut session, OWNER);
    let moderator = connect(&mut session, MOD);
    let viewer = connect(&mut session, VIEWER);
    let id = session.submit(viewer, 1, "hello", 0).unwrap();
    assert_eq!(session.revoke_moderator(viewer, MOD), Err(Error::Forbidden));
    session.revoke_moderator(owner, MOD).unwrap();
    session.apply_policy(2, &[MOD], &[]).unwrap();
    assert_eq!(session.delete(moderator, id, 0), Err(Error::Forbidden));
    assert_eq!(session.submit(moderator, 1, "viewer role", 0), Ok(2));
    let queued = events(&mut session, owner);
    assert!(matches!(queued.last(), Some(Event::Chat(message)) if message.role == Role::Viewer));
}

#[test]
fn presence_counts_authenticated_identities_coalesces_and_excludes_owner() {
    let mut session = setup();
    let _owner = connect(&mut session, OWNER);
    let first = connect(&mut session, VIEWER);
    let second = connect(&mut session, VIEWER);
    assert_eq!(
        session.presence(0),
        Ok(Some(Presence {
            viewers: 1,
            updated_at_ms: 0
        }))
    );
    assert!(session.disconnect(first));
    assert!(!session.disconnect(first));
    assert_eq!(session.presence(1_000), Ok(None));
    let other = connect(&mut session, OTHER);
    assert_eq!(session.presence(1_999), Ok(None));
    assert_eq!(
        session.presence(2_000),
        Ok(Some(Presence {
            viewers: 2,
            updated_at_ms: 2_000
        }))
    );
    assert!(session.disconnect(other));
    assert!(session.disconnect(second));
    let reconnected = connect(&mut session, VIEWER);
    assert!(!session.disconnect(second));
    assert_eq!(
        session.presence(4_000),
        Ok(Some(Presence {
            viewers: 1,
            updated_at_ms: 4_000
        }))
    );
    assert_eq!(session.presence(6_000), Ok(None));
    assert!(session.disconnect(reconnected));
    assert_eq!(
        session.presence(6_001),
        Ok(Some(Presence {
            viewers: 0,
            updated_at_ms: 6_001
        }))
    );
}

#[test]
fn overrun_fences_one_recipient_and_snapshot_preserves_deletion() {
    let mut session = setup();
    let owner = connect(&mut session, OWNER);
    let fast = connect(&mut session, VIEWER);
    let slow = connect(&mut session, OTHER);
    for sequence in 1..=(MAX_QUEUE + 1) as u64 {
        assert_eq!(
            session.submit(owner, sequence, "message", sequence * REFILL_MS),
            Ok(sequence)
        );
        assert_eq!(events(&mut session, fast).len(), 1);
    }
    assert!(matches!(session.drain(slow), Ok(Delivery::ResyncRequired)));
    let deleted = 23;
    session
        .delete(owner, deleted, (MAX_QUEUE + 1) as u64 * REFILL_MS)
        .unwrap();
    assert!(matches!(session.drain(slow), Ok(Delivery::ResyncRequired)));
    assert!(
        matches!(&events(&mut session, fast)[..], [Event::Deleted { id, .. }] if *id == deleted)
    );
    assert!(
        session
            .snapshot(slow)
            .unwrap()
            .iter()
            .all(|message| message.id != deleted)
    );
    assert!(events(&mut session, slow).is_empty());

    let next = (MAX_QUEUE + 2) as u64;
    assert_eq!(
        session.submit(owner, next, "fresh", next * REFILL_MS),
        Ok(next)
    );
    assert!(
        matches!(&events(&mut session, slow)[..], [Event::Chat(message)] if message.id == next)
    );
}

#[test]
fn history_identity_connection_and_policy_budgets_fail_closed() {
    let mut session = setup();
    let owner = connect(&mut session, OWNER);
    for sequence in 1..=(MAX_HISTORY + 5) as u64 {
        assert_eq!(
            session.submit(owner, sequence, "message", sequence * REFILL_MS),
            Ok(sequence)
        );
    }
    let snapshot = session.snapshot(owner).unwrap();
    assert_eq!(snapshot.len(), MAX_HISTORY);
    assert_eq!(snapshot[0].id, 6);
    assert_eq!(
        session.delete(owner, 5, 205 * REFILL_MS),
        Err(Error::MessageUnavailable)
    );
    assert_eq!(
        session.apply_policy(2, &[], &vec![MOD; MAX_POLICY_ENTRIES + 1]),
        Err(Error::Capacity)
    );

    for id in 0..(MAX_IDENTITIES - 1) as u64 {
        let connection = connect(&mut session, synthetic_agent(id));
        assert!(session.disconnect(connection));
    }
    assert_eq!(
        session.connect(admission(OTHER)).err(),
        Some(Error::Capacity)
    );
    let known = synthetic_agent(0);
    let handles: Vec<_> = (0..MAX_CONNECTIONS_PER_IDENTITY)
        .map(|_| connect(&mut session, known))
        .collect();
    assert_eq!(
        session.connect(admission(known)).err(),
        Some(Error::Capacity)
    );
    assert!(session.disconnect(handles[0]));
    assert!(session.connect(admission(known)).is_ok());
}

#[test]
fn reserves_capacity_for_owner_and_releases_all_connections_at_termination() {
    let mut session = setup();
    for id in 0..(MAX_ACTIVE_CONNECTIONS - 1) as u64 {
        connect(&mut session, synthetic_agent(id));
    }
    assert_eq!(
        session.connect(admission(VIEWER)).err(),
        Some(Error::Capacity)
    );
    let owner = connect(&mut session, OWNER);
    let closed = session.end();
    assert_eq!(closed.len(), MAX_ACTIVE_CONNECTIONS);
    assert!(closed.contains(&owner));
    assert!(session.end().is_empty());
    assert!(!session.disconnect(owner));
    assert_eq!(
        session.connect(admission(OWNER)).err(),
        Some(Error::SessionEnded)
    );
    assert_eq!(
        session.submit(owner, 1, "ended", 0),
        Err(Error::SessionEnded)
    );
    assert_eq!(session.presence(0), Err(Error::SessionEnded));
    assert!(session.history.is_empty());
    assert!(session.identities.is_empty());
}
