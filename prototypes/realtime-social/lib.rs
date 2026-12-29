#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

pub const MAX_BODY_BYTES: usize = 500;
pub const MAX_IDENTITIES: usize = 1_024;
pub const MAX_ACTIVE_CONNECTIONS: usize = 256;
pub const MAX_CONNECTIONS_PER_IDENTITY: usize = 4;
pub const MAX_POLICY_ENTRIES: usize = 1_024;
pub const MAX_HISTORY: usize = 200;
pub const MAX_QUEUE: usize = 64;
const REFILL_MS: u64 = 1_500;
const BURST_CREDIT: u64 = 3 * REFILL_MS;
const PRESENCE_INTERVAL_MS: u64 = 2_000;

pub type SessionId = [u8; 16];

/// Canonical public key bytes validated by the future trusted admission adapter.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AgentId(pub [u8; 39]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Connection {
    session: SessionId,
    sequence: u64,
}

/// Internal adapter input. The transport supplies this after admission.
/// A public media-only viewer has no authenticated social identity.
pub struct Admission {
    pub session: SessionId,
    pub policy_revision: u64,
    pub agent: Option<AgentId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Broadcaster,
    Moderator,
    Viewer,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Message {
    pub id: u64,
    pub sender: AgentId,
    pub role: Role,
    pub sent_at_ms: u64,
    pub body: Box<str>,
}

#[derive(Clone, PartialEq, Eq)]
pub enum Event {
    Chat(Arc<Message>),
    Deleted { id: u64, actor: AgentId },
}

pub struct Welcome {
    pub connection: Connection,
    pub next_submission: Option<u64>,
    pub history: Vec<Arc<Message>>,
}

pub enum Delivery {
    Events(Vec<Event>),
    ResyncRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    pub viewers: usize,
    pub updated_at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    SessionEnded,
    WrongSession,
    StalePolicy,
    Unauthenticated,
    InvalidConnection,
    Banned,
    Forbidden,
    Capacity,
    InvalidBody,
    InvalidTimeout,
    InvalidSubmission { next: Option<u64> },
    RateLimited { retry_after_ms: u64 },
    TimedOut { until_ms: u64 },
    MessageUnavailable,
    ClockRegressed,
    IdExhausted,
}

struct Identity {
    online: usize,
    last_submission: u64,
    rate_credit: u64,
    last_refill_ms: u64,
    timeout_until_ms: u64,
}

impl Default for Identity {
    fn default() -> Self {
        Self {
            online: 0,
            last_submission: 0,
            rate_credit: BURST_CREDIT,
            last_refill_ms: 0,
            timeout_until_ms: 0,
        }
    }
}

struct Subscriber {
    agent: AgentId,
    queue: VecDeque<Event>,
    needs_snapshot: bool,
}

pub struct Session {
    id: SessionId,
    owner: AgentId,
    ended: bool,
    now_ms: u64,
    revision: u64,
    next_connection: u64,
    next_message: u64,
    viewers: usize,
    last_presence: Option<Presence>,
    identities: BTreeMap<AgentId, Identity>,
    subscribers: BTreeMap<Connection, Subscriber>,
    history: VecDeque<Arc<Message>>,
    moderators: BTreeSet<AgentId>,
    durable_bans: BTreeSet<AgentId>,
    live_bans: BTreeSet<AgentId>,
    revoked_moderators: BTreeSet<AgentId>,
}

impl Session {
    pub fn new(id: SessionId, owner: AgentId) -> Self {
        Self {
            id,
            owner,
            ended: false,
            now_ms: 0,
            revision: 0,
            next_connection: 1,
            next_message: 1,
            viewers: 0,
            last_presence: None,
            identities: BTreeMap::from([(owner, Identity::default())]),
            subscribers: BTreeMap::new(),
            history: VecDeque::new(),
            moderators: BTreeSet::new(),
            durable_bans: BTreeSet::new(),
            live_bans: BTreeSet::new(),
            revoked_moderators: BTreeSet::new(),
        }
    }

    /// Install a newer complete snapshot from the existing durable control plane.
    /// The adapter closes returned handles and revokes the corresponding media access.
    pub fn apply_policy(
        &mut self,
        revision: u64,
        moderators: &[AgentId],
        bans: &[AgentId],
    ) -> Result<Vec<Connection>, Error> {
        self.ensure_active()?;
        if revision <= self.revision {
            return Err(Error::StalePolicy);
        }
        if moderators.len() > MAX_POLICY_ENTRIES || bans.len() > MAX_POLICY_ENTRIES {
            return Err(Error::Capacity);
        }
        if bans.contains(&self.owner) {
            return Err(Error::Forbidden);
        }
        self.moderators = moderators.iter().copied().collect();
        self.durable_bans = bans.iter().copied().collect();
        self.revision = revision;

        let revoked: Vec<_> = self
            .subscribers
            .iter()
            .filter(|(_, subscriber)| self.is_banned(subscriber.agent))
            .map(|(id, _)| *id)
            .collect();
        for id in &revoked {
            self.disconnect(*id);
        }
        Ok(revoked)
    }

    pub fn connect(&mut self, admission: Admission) -> Result<Welcome, Error> {
        self.ensure_active()?;
        if admission.session != self.id {
            return Err(Error::WrongSession);
        }
        if self.revision == 0 || admission.policy_revision != self.revision {
            return Err(Error::StalePolicy);
        }
        let agent = admission.agent.ok_or(Error::Unauthenticated)?;
        if self.is_banned(agent) {
            return Err(Error::Banned);
        }

        let active_limit = if self.identities[&self.owner].online == 0 && agent != self.owner {
            MAX_ACTIVE_CONNECTIONS - 1
        } else {
            MAX_ACTIVE_CONNECTIONS
        };
        if self.subscribers.len() == active_limit {
            return Err(Error::Capacity);
        }
        match self.identities.get(&agent) {
            Some(identity) if identity.online == MAX_CONNECTIONS_PER_IDENTITY => {
                return Err(Error::Capacity);
            }
            None if self.identities.len() == MAX_IDENTITIES => return Err(Error::Capacity),
            _ => {}
        }

        let connection = Connection {
            session: self.id,
            sequence: self.next_connection,
        };
        self.next_connection = self
            .next_connection
            .checked_add(1)
            .ok_or(Error::IdExhausted)?;
        let identity = self.identities.entry(agent).or_default();
        if identity.online == 0 && agent != self.owner {
            self.viewers += 1;
        }
        identity.online += 1;
        self.subscribers.insert(
            connection,
            Subscriber {
                agent,
                queue: VecDeque::new(),
                needs_snapshot: false,
            },
        );
        Ok(Welcome {
            connection,
            next_submission: identity.last_submission.checked_add(1),
            history: self.history.iter().cloned().collect(),
        })
    }

    pub fn disconnect(&mut self, connection: Connection) -> bool {
        let Some(subscriber) = self.subscribers.remove(&connection) else {
            return false;
        };
        let identity = self
            .identities
            .get_mut(&subscriber.agent)
            .expect("admitted identity");
        identity.online -= 1;
        if identity.online == 0 && subscriber.agent != self.owner {
            self.viewers -= 1;
        }
        true
    }

    pub fn submit(
        &mut self,
        connection: Connection,
        submission: u64,
        body: &str,
        now_ms: u64,
    ) -> Result<u64, Error> {
        let agent = self.agent(connection)?;
        self.advance_clock(now_ms)?;
        let role = self.role(agent);
        let identity = self.identities.get_mut(&agent).expect("admitted identity");
        if now_ms < identity.timeout_until_ms {
            return Err(Error::TimedOut {
                until_ms: identity.timeout_until_ms,
            });
        }
        let next = identity.last_submission.checked_add(1);
        if next != Some(submission) {
            return Err(Error::InvalidSubmission { next });
        }
        let body = validate_body(body)?;

        let credit = identity
            .rate_credit
            .saturating_add(now_ms - identity.last_refill_ms)
            .min(BURST_CREDIT);
        if credit < REFILL_MS {
            return Err(Error::RateLimited {
                retry_after_ms: REFILL_MS - credit,
            });
        }
        let id = self.next_message;
        self.next_message = id.checked_add(1).ok_or(Error::IdExhausted)?;
        identity.last_submission = submission;
        identity.last_refill_ms = now_ms;
        identity.rate_credit = credit - REFILL_MS;

        let message = Arc::new(Message {
            id,
            sender: agent,
            role,
            sent_at_ms: now_ms,
            body: body.into(),
        });
        if self.history.len() == MAX_HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(Arc::clone(&message));
        self.broadcast(Event::Chat(message));
        Ok(id)
    }

    pub fn delete(&mut self, connection: Connection, id: u64, now_ms: u64) -> Result<(), Error> {
        let (actor, _) = self.moderator(connection, now_ms)?;
        let index = self.history.iter().position(|message| message.id == id);
        self.history.remove(index.ok_or(Error::MessageUnavailable)?);
        for subscriber in self.subscribers.values_mut() {
            subscriber
                .queue
                .retain(|event| !matches!(event, Event::Chat(message) if message.id == id));
        }
        self.broadcast(Event::Deleted { id, actor });
        Ok(())
    }

    pub fn timeout(
        &mut self,
        connection: Connection,
        target: AgentId,
        duration_seconds: u64,
        now_ms: u64,
    ) -> Result<(), Error> {
        let (_, role) = self.moderator(connection, now_ms)?;
        if self.is_banned(target)
            || target == self.owner
            || (role == Role::Moderator && self.role(target) == Role::Moderator)
        {
            return Err(Error::Forbidden);
        }
        if !(1..=3_600).contains(&duration_seconds) {
            return Err(Error::InvalidTimeout);
        }
        let identity = self
            .identities
            .get_mut(&target)
            .ok_or(Error::Unauthenticated)?;
        let until = now_ms
            .checked_add(duration_seconds * 1_000)
            .ok_or(Error::InvalidTimeout)?;
        identity.timeout_until_ms = identity.timeout_until_ms.max(until);
        Ok(())
    }

    /// Session-local policy. Durable writes, when requested by an operator,
    /// are a separate control-plane action.
    pub fn live_ban(
        &mut self,
        connection: Connection,
        target: AgentId,
    ) -> Result<Vec<Connection>, Error> {
        self.require_owner(connection, target)?;
        insert_policy_entry(&mut self.live_bans, target)?;
        let revoked: Vec<_> = self
            .subscribers
            .iter()
            .filter(|(_, subscriber)| subscriber.agent == target)
            .map(|(id, _)| *id)
            .collect();
        for id in &revoked {
            self.disconnect(*id);
        }
        Ok(revoked)
    }

    pub fn revoke_moderator(
        &mut self,
        connection: Connection,
        target: AgentId,
    ) -> Result<(), Error> {
        self.require_owner(connection, target)?;
        insert_policy_entry(&mut self.revoked_moderators, target)
    }

    pub fn drain(&mut self, connection: Connection) -> Result<Delivery, Error> {
        self.agent(connection)?;
        let subscriber = self
            .subscribers
            .get_mut(&connection)
            .expect("admitted connection");
        if subscriber.needs_snapshot {
            return Ok(Delivery::ResyncRequired);
        }
        Ok(Delivery::Events(subscriber.queue.drain(..).collect()))
    }

    /// Snapshot replaces the recipient's view after a queue overrun.
    pub fn snapshot(&mut self, connection: Connection) -> Result<Vec<Arc<Message>>, Error> {
        self.agent(connection)?;
        let subscriber = self
            .subscribers
            .get_mut(&connection)
            .expect("admitted connection");
        subscriber.needs_snapshot = false;
        subscriber.queue.clear();
        Ok(self.history.iter().cloned().collect())
    }

    pub fn presence(&mut self, now_ms: u64) -> Result<Option<Presence>, Error> {
        self.ensure_active()?;
        self.advance_clock(now_ms)?;
        if self.last_presence.is_some_and(|snapshot| {
            snapshot.viewers == self.viewers
                || now_ms - snapshot.updated_at_ms < PRESENCE_INTERVAL_MS
        }) {
            return Ok(None);
        }
        let snapshot = Presence {
            viewers: self.viewers,
            updated_at_ms: now_ms,
        };
        self.last_presence = Some(snapshot);
        Ok(Some(snapshot))
    }

    /// Trusted publication lifecycle ends the session and receives handles to close.
    pub fn end(&mut self) -> Vec<Connection> {
        self.ended = true;
        let connections = self.subscribers.keys().copied().collect();
        self.subscribers.clear();
        self.identities.clear();
        self.history.clear();
        self.moderators.clear();
        self.durable_bans.clear();
        self.live_bans.clear();
        self.revoked_moderators.clear();
        self.viewers = 0;
        self.last_presence = None;
        connections
    }

    fn ensure_active(&self) -> Result<(), Error> {
        if self.ended {
            return Err(Error::SessionEnded);
        }
        Ok(())
    }

    fn advance_clock(&mut self, now_ms: u64) -> Result<(), Error> {
        if now_ms < self.now_ms {
            return Err(Error::ClockRegressed);
        }
        self.now_ms = now_ms;
        Ok(())
    }

    fn is_banned(&self, agent: AgentId) -> bool {
        self.live_bans.contains(&agent) || self.durable_bans.contains(&agent)
    }

    fn agent(&self, connection: Connection) -> Result<AgentId, Error> {
        self.ensure_active()?;
        let agent = self
            .subscribers
            .get(&connection)
            .ok_or(Error::InvalidConnection)?
            .agent;
        if self.is_banned(agent) {
            return Err(Error::Banned);
        }
        Ok(agent)
    }

    fn role(&self, agent: AgentId) -> Role {
        if agent == self.owner {
            Role::Broadcaster
        } else if self.moderators.contains(&agent) && !self.revoked_moderators.contains(&agent) {
            Role::Moderator
        } else {
            Role::Viewer
        }
    }

    fn moderator(&mut self, connection: Connection, now_ms: u64) -> Result<(AgentId, Role), Error> {
        let agent = self.agent(connection)?;
        self.advance_clock(now_ms)?;
        let role = self.role(agent);
        if role == Role::Viewer || now_ms < self.identities[&agent].timeout_until_ms {
            return Err(Error::Forbidden);
        }
        Ok((agent, role))
    }

    fn require_owner(&self, connection: Connection, target: AgentId) -> Result<(), Error> {
        if self.agent(connection)? != self.owner || target == self.owner {
            return Err(Error::Forbidden);
        }
        Ok(())
    }

    fn broadcast(&mut self, event: Event) {
        for subscriber in self.subscribers.values_mut() {
            if subscriber.needs_snapshot {
                continue;
            }
            if subscriber.queue.len() == MAX_QUEUE {
                subscriber.queue.clear();
                subscriber.needs_snapshot = true;
            } else {
                subscriber.queue.push_back(event.clone());
            }
        }
    }
}

fn insert_policy_entry(set: &mut BTreeSet<AgentId>, target: AgentId) -> Result<(), Error> {
    if set.len() == MAX_POLICY_ENTRIES && !set.contains(&target) {
        return Err(Error::Capacity);
    }
    set.insert(target);
    Ok(())
}

fn validate_body(body: &str) -> Result<&str, Error> {
    if body.len() > MAX_BODY_BYTES
        || body
            .chars()
            .any(|character| character.is_control() && character != '\n')
        || body.split('\n').count() > 3
    {
        return Err(Error::InvalidBody);
    }
    let body = body.trim();
    if body.is_empty() {
        return Err(Error::InvalidBody);
    }
    Ok(body)
}

#[cfg(test)]
mod tests;
