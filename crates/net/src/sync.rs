//! Keeps the rooms in step with the control service, and does the admins' duties.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::{
    Id, Refused, Signer,
    documents::Join,
    envelope::Envelope,
    rooms::{Right, Room, Rooms},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::time::{sleep, sleep_until, timeout};
use tokio_websockets::Message;
use tracing::{info, warn};

use crate::{
    book::{Book, From},
    control::{Control, ControlError, Live},
    util::{lock, random_ms, unix_now},
};

const PING: Duration = Duration::from_secs(60);
/// Without a word for so long, not even a `pong`, the connection is dead.
const SILENCE: Duration = Duration::from_secs(150);
const MAX_WAIT: Duration = Duration::from_secs(60);
const DUTIES: Duration = Duration::from_secs(30);
const TRIES: usize = 5;

/// Why the control service is of no use now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    Down(String),
    Clock,
}

pub struct Keeper {
    pub book: Arc<Book>,
    pub control: Control,
    trouble: Mutex<Option<Trouble>>,
    /// One change at a time: each builds on the one before.
    changing: tokio::sync::Mutex<()>,
}

type Result<T> = std::result::Result<T, ControlError>;

impl Keeper {
    pub fn new(book: Arc<Book>, control: Control) -> Self {
        Keeper {
            book,
            control,
            trouble: Mutex::default(),
            changing: tokio::sync::Mutex::default(),
        }
    }

    pub fn trouble(&self) -> Option<Trouble> {
        lock(&self.trouble).clone()
    }

    /// Remembers whether the service can be used.
    pub fn note<T>(&self, result: Result<T>) -> Result<T> {
        let now = match &result {
            Err(ControlError::Down(why)) => Some(Trouble::Down(why.clone())),
            Err(ControlError::Clock) => Some(Trouble::Clock),
            _ => None,
        };
        let before = std::mem::replace(&mut *lock(&self.trouble), now.clone());
        match (before, now) {
            (None, Some(_)) => {
                if let Err(e) = &result {
                    warn!("{e}");
                }
            }
            (Some(_), None) => info!("the control service can be reached again"),
            _ => {}
        }
        result
    }

    /// Follows the service for as long as it is polled.
    pub async fn follow(&self) {
        let mut wait = Duration::from_secs(1);
        let mut changed = self.book.subscribe();
        loop {
            changed.borrow_and_update();
            let start = Instant::now();
            let Err(e) = self.session().await;
            self.book.forget_online();
            match e {
                // Not in any room yet, or banned.
                ControlError::Refused { .. } => {
                    let rooms = self.book.room_ids();
                    let joined =
                        async { while self.book.room_ids() == rooms && changed.changed().await.is_ok() {} };
                    let _ = timeout(MAX_WAIT, joined).await;
                }
                _ => {
                    if start.elapsed() > MAX_WAIT {
                        wait = Duration::from_secs(1);
                    }
                    let ms = wait.as_millis() as u64;
                    sleep(random_ms(ms / 2, ms)).await;
                    wait = (wait * 2).min(MAX_WAIT);
                }
            }
        }
    }

    async fn session(&self) -> Result<std::convert::Infallible> {
        self.reserve().await;
        let address = self.note(self.control.register(None).await)?;
        if let Err(e) = self.book.registered(address) {
            warn!("cannot use the address of this device: {e}");
        }
        let mut socket = self.note(self.control.live().await)?;
        let mut changed = self.book.subscribe();
        let mut subscribed = Vec::new();
        let lost = |why: &str| ControlError::Down(why.into());
        let mut ping = tokio::time::interval(PING);
        let mut last_heard = tokio::time::Instant::now();
        self.fetch_registry().await?;
        loop {
            changed.borrow_and_update();
            let rooms = self.book.room_ids();
            if rooms != subscribed {
                // First listen, then fetch: no change is missed in between.
                let message = Message::text(json!({"rooms": rooms}).to_string());
                socket
                    .send(message)
                    .await
                    .map_err(|_| lost("the connection ended"))?;
                for room in rooms.iter().filter(|r| !subscribed.contains(r)) {
                    self.reserve().await;
                    self.fetch(room).await?;
                }
                last_heard = tokio::time::Instant::now();
                subscribed = rooms;
            }
            tokio::select! {
                message = socket.next() => {
                    let Some(Ok(message)) = message else {
                        return self.note(Err(lost("the connection ended")));
                    };
                    last_heard = tokio::time::Instant::now();
                    if let Some(text) = message.as_text().filter(|t| *t != "pong") {
                        match serde_json::from_str(text) {
                            Ok(live) => self.hear(live),
                            Err(_) => info!("the control service said something unknown"),
                        }
                    }
                }
                _ = ping.tick() => {
                    let sent = socket.send(Message::text("ping")).await;
                    sent.map_err(|_| lost("the connection ended"))?;
                }
                _ = changed.changed() => {}
                rooms = self.book.wanted(|| self.control.has_reserve()) => {
                    // One missing document often leaves several others hanging.
                    sleep(Duration::from_millis(500)).await;
                    for room in rooms {
                        self.fetch(&room).await?;
                    }
                }
                () = sleep_until(last_heard + SILENCE) => {
                    return self.note(Err(lost("it fell silent")));
                }
            }
        }
    }

    /// Waits until a request that the user did not ask for is all right.
    async fn reserve(&self) {
        while !self.control.has_reserve() {
            sleep(Duration::from_secs(1)).await;
        }
    }

    fn hear(&self, live: Live) {
        const FROM: From = From::ControlService;
        match live {
            Live::Room { room, doc } | Live::Join { room, doc } | Live::Invite { room, doc } => {
                self.book.take(&doc, Some(&room), FROM);
            }
            Live::Registry { doc } => self.book.take(&doc, None, FROM),
            Live::Online { room, ids } => self.book.set_online(room, ids),
            Live::Closed { room } => {
                info!("the control service has closed a room for this device");
                self.book.set_closed(room, true);
            }
        }
    }

    pub async fn fetch_registry(&self) -> Result<()> {
        if let Some(registry) = self.note(self.control.registry().await)? {
            self.book.take(&registry, None, From::ControlService);
        }
        Ok(())
    }

    /// Takes over what the service knows about a room. Returns the invites with which somebody has joined there. An
    /// error only if the service cannot be used.
    pub async fn fetch(&self, room: &Id) -> Result<BTreeSet<Id>> {
        let mut joined = BTreeSet::new();
        match self.note(self.control.room(room).await) {
            Ok(view) => {
                self.book.set_closed(*room, false);
                let joins = view.joins.iter().filter_map(|j| j.open_as::<Join>().ok());
                joined.extend(joins.map(|j| j.content().invite));
                for document in view.documents() {
                    self.book.take(&document, None, From::ControlService);
                }
            }
            Err(ControlError::Refused { .. }) => self.book.set_closed(*room, true),
            Err(e) => return Err(e),
        }
        Ok(joined)
    }

    /// Builds documents on the newest state, publishes them, and then accepts them here. If somebody else was
    /// faster, builds them again on top of theirs. If the service refuses them, builds them again without the joins that
    /// it does not know: with one that it finds wrong, anybody who holds an invite could stop every change.
    pub async fn change(
        &self,
        room: &Id,
        build: impl Fn(&Rooms, &dyn Signer, u64) -> std::result::Result<Vec<Envelope>, Refused>,
    ) -> Result<()> {
        let _one = self.changing.lock().await;
        let signer = self.book.signer(room);
        let mut result = Err(ControlError::Conflict(None));
        let mut unwanted = BTreeSet::new();
        for _ in 0..TRIES {
            let known = self.fetch(room).await?;
            let rooms = self.book.snapshot().ok_or(Refused::UnknownRoom)?;
            let joined = rooms
                .room(room)
                .into_iter()
                .flat_map(Room::joined)
                .map(|j| j.invite);
            let unknown: BTreeSet<Id> = joined.filter(|invite| !known.contains(invite)).collect();
            let rooms = rooms.without_joins(room, unwanted.clone());
            let documents = build(&rooms, &*signer, unix_now())?;
            result = self.publish(room, &documents).await;
            match &result {
                Err(ControlError::Conflict(current)) => {
                    if let Some(current) = current {
                        self.send_newer(&rooms, room, current).await;
                    }
                    sleep(random_ms(50, 500)).await;
                }
                Err(ControlError::Refused { .. }) if !unknown.is_subset(&unwanted) => unwanted = unknown,
                _ => return result,
            }
        }
        result
    }

    async fn publish(&self, room: &Id, documents: &[Envelope]) -> Result<()> {
        for document in documents {
            self.note(self.control.publish(room, document).await)?;
            self.book.accept(document, From::ControlService)?;
        }
        Ok(())
    }

    /// If this device knows newer rules or a newer list than the service, for example from another member while the
    /// service was away, the service needs them first.
    async fn send_newer(&self, rooms: &Rooms, room: &Id, current: &Envelope) {
        let Some(known) = rooms.room(room) else { return };
        for document in known
            .documents()
            .iter()
            .filter(|d| d.kind == current.kind && *d != current)
        {
            // It keeps what it has if that is newer.
            let _ = self.control.publish(room, document).await;
        }
    }

    /// Writes joins into the member lists and renews them, where this device may.
    pub async fn do_duties(&self) {
        let mut changed = self.book.subscribe();
        loop {
            changed.borrow_and_update();
            for room in self.book.room_ids() {
                if !self.has_duty(&room) || !self.control.has_reserve() {
                    continue;
                }
                // Another admin may be about to do the same.
                sleep(random_ms(500, 3000)).await;
                if !self.has_duty(&room) {
                    continue;
                }
                let done = self
                    .change(&room, |rooms, signer, now| {
                        if let Some(list) = rooms.merge_joins(&room, signer, now)? {
                            return Ok(vec![list]);
                        }
                        match rooms.renewal_due(&room, now) {
                            true => Ok(vec![rooms.renew(&room, signer, now)?]),
                            false => Ok(vec![]),
                        }
                    })
                    .await;
                if let Err(e) = done {
                    info!("could not bring a member list up to date: {e}");
                    sleep(DUTIES).await;
                }
            }
            let _ = timeout(DUTIES, changed.changed()).await;
        }
    }

    fn has_duty(&self, room: &Id) -> bool {
        let signer = self.book.signer(room);
        let has = |rooms: &Rooms| {
            let known = rooms.room(room)?;
            let now = unix_now();
            let due = || {
                let joins = rooms.merge_joins(room, &*signer, now);
                rooms.renewal_due(room, now) || matches!(joins, Ok(Some(_)))
            };
            Some(!self.book.is_closed(room) && rooms.may(known, &signer.id(), Right::SignMembers) && due())
        };
        self.book
            .snapshot()
            .and_then(|rooms| has(&rooms))
            .unwrap_or(false)
    }
}
