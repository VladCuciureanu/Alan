//! Keeps the rooms in step with their front desks, and does the admins' duties.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use alan_core::{
    Id, Refused, Signer,
    desk::{Desk, is_on_this_pc},
    documents::Join,
    envelope::Envelope,
    rooms::{Right, Room, Rooms},
    sealed::Kind,
    words::words,
};
use anyhow::Result as Any;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    sync::watch,
    task::{AbortHandle, JoinSet},
    time::{sleep, timeout},
};
use tracing::{info, warn};

use crate::{
    book::{Book, From, room_of},
    control::{BUSY, DeskError, Hear, Hello, Line, News, Rights, Shown, check},
    relay::Home,
    util::{fill, lock, random_ms, unix_now},
};

const MAX_WAIT: Duration = Duration::from_secs(60);
/// Where it makes no sense to ask again soon: the daily quota is used up, or this device is not wanted.
const LONG_WAIT: Duration = Duration::from_secs(600);
const DUTIES: Duration = Duration::from_secs(30);
pub(crate) const TRIES: usize = 5;

pub struct Keeper {
    pub book: Arc<Book>,
    /// Whether a front desk on this PC counts, which is for tests only.
    on_this_pc: bool,
    lines: Mutex<Vec<Arc<Line>>>,
    hear: Arc<Hear>,
    /// The relay in use.
    relay: watch::Receiver<Option<Home>>,
    /// Backup codes of owner keys that nobody has seen yet, because setting up did not get to its end.
    pub(crate) unshown: Mutex<HashMap<Id, String>>,
}

type Result<T> = std::result::Result<T, DeskError>;

/// The answer to `rooms` about one room.
#[derive(Deserialize)]
struct Newer {
    #[serde(default)]
    docs: Vec<Envelope>,
    #[serde(default)]
    open: bool,
}

/// What this device last said about where it is, and for which secrets.
type Told = (Option<String>, BTreeMap<Id, Id>);

impl Keeper {
    /// `named`: a front desk that this Alan was started with.
    pub fn new(book: Arc<Book>, named: Option<&str>, relay: watch::Receiver<Option<Home>>) -> Any<Self> {
        named.map_or(Ok(()), |address| check(address, true))?;
        let hearing = book.clone();
        Ok(Keeper {
            book,
            on_this_pc: named.is_some_and(is_on_this_pc),
            lines: Mutex::default(),
            hear: Arc::new(move |desk, news| hear(&hearing, desk, news)),
            relay,
            unshown: Mutex::default(),
        })
    }

    /// Whether a code may lead to this front desk. One on this PC counts only if Alan was started with one there.
    pub fn check(&self, desk: &Desk) -> std::result::Result<(), Refused> {
        check(&desk.address, self.on_this_pc)
    }

    pub fn line(&self, desk: &Desk) -> Result<Arc<Line>> {
        self.check(desk)?;
        let mut lines = lock(&self.lines);
        if let Some(line) = lines.iter().find(|l| l.desk == *desk) {
            return Ok(line.clone());
        }
        let line = Line::new(desk.clone(), self.book.device().clone(), self.hear.clone());
        let line = Arc::new(line.map_err(|e| DeskError::Down(format!("{e:#}")))?);
        lines.push(line.clone());
        Ok(line)
    }

    pub fn line_of(&self, room: &Id) -> Result<Arc<Line>> {
        let desk = self.book.with_room(room, |_, r| r.desk().clone());
        self.line(&desk.ok_or(Refused::UnknownRoom)?)
    }

    /// Connects, and remembers that this front desk knows this device.
    pub async fn connect(&self, line: &Line, shown: Shown<'_>) -> Result<Hello> {
        self.connect_as(line, shown, None).await
    }

    /// `name`: how somebody calls it.
    pub async fn connect_as(&self, line: &Line, shown: Shown<'_>, name: Option<&str>) -> Result<Hello> {
        let hello = line.connect(shown).await?;
        self.book.set_desk_relay(hello.desk, hello.relay.clone());
        if let Err(e) = self.book.registered_as(&line.desk, name) {
            warn!("cannot store the settings: {e}");
        }
        Ok(hello)
    }

    /// For the window.
    pub fn desks(&self) -> Vec<Value> {
        let names = self.book.settings().desk_names;
        let shown = |desk: &Desk| {
            let rights = self.line(desk).ok().and_then(|l| l.hello()).map(|h| h.rights);
            let may = |right: fn(&Rights) -> bool| rights.as_ref().is_some_and(right);
            json!({
                "id": desk.id, "address": desk.address, "words": words(&desk.id), "name": names.get(&desk.id),
                "up": rights.is_some(), "create": may(|r| r.create), "owner": may(|r| r.owner),
                "invites_let_in": rights.as_ref().is_none_or(|r| r.invites_let_in),
            })
        };
        self.book.desks().iter().map(shown).collect()
    }

    /// The most important thing that is wrong with the front desks. One that is away counts only if all are.
    pub fn trouble(&self) -> Option<DeskError> {
        let lines = self
            .book
            .desks()
            .iter()
            .filter_map(|d| self.line(d).ok())
            .collect::<Vec<_>>();
        let all: Vec<_> = lines.iter().map(|l| l.standing().borrow().clone()).collect();
        let mut troubles: Vec<_> = all.iter().filter_map(|s| s.trouble.clone()).collect();
        let away = troubles.len() == all.len();
        let rank = |e: &DeskError| match e {
            DeskError::Clock => 0,
            DeskError::Newer => 1,
            DeskError::Changed => 2,
            DeskError::Refused { code, .. } if code == "older_desk" => 3,
            _ => 4,
        };
        troubles.sort_by_key(rank);
        troubles.into_iter().next().filter(|e| away || rank(e) < 4)
    }

    /// Follows all front desks for as long as it is polled.
    pub async fn follow(self: &Arc<Self>) {
        let mut changed = self.book.subscribe();
        // Ends with this.
        let mut running = JoinSet::new();
        let mut desks: HashMap<Desk, AbortHandle> = HashMap::new();
        loop {
            changed.borrow_and_update();
            let wanted = self.book.desks();
            desks.retain(|desk, task| {
                let stays = wanted.contains(desk);
                if !stays {
                    task.abort();
                }
                stays
            });
            for desk in wanted {
                desks.entry(desk).or_insert_with_key(|desk| {
                    let (keeper, desk) = (self.clone(), desk.clone());
                    running.spawn(async move { keeper.follow_one(&desk).await })
                });
            }
            while running.try_join_next().is_some() {}
            if changed.changed().await.is_err() {
                return;
            }
        }
    }

    async fn follow_one(&self, desk: &Desk) {
        let Ok(line) = self.line(desk) else {
            return warn!("{} is no address of a front desk", desk.address);
        };
        let _following = line.follow();
        let _said = Said(&self.book, desk.id);
        let mut wait = Duration::from_secs(1);
        let mut changed = self.book.subscribe();
        loop {
            let start = Instant::now();
            let Err(e) = self.session(&line, desk).await;
            self.book.forget_online(&desk.id);
            if e == DeskError::Changed && self.forget_left_over(desk) {
                return;
            }
            let again_soon = matches!(&e, DeskError::Down(why) if why != BUSY);
            if again_soon {
                if start.elapsed() > MAX_WAIT {
                    wait = Duration::from_secs(1);
                }
                let ms = wait.as_millis() as u64;
                sleep(random_ms(ms / 2, ms)).await;
                wait = (wait * 2).min(MAX_WAIT);
            } else {
                let rooms = self.book.rooms_at(&desk.id);
                let joined = async {
                    while self.book.rooms_at(&desk.id) == rooms && changed.changed().await.is_ok() {}
                };
                let _ = timeout(LONG_WAIT, joined).await;
            }
        }
    }

    /// True if it was one, and is gone.
    fn forget_left_over(&self, desk: &Desk) -> bool {
        let forgotten = self.book.is_left_over(desk).then(|| self.book.forget_desk(desk));
        match forgotten {
            Some(Err(e)) => {
                warn!("cannot store the settings: {e}");
                false
            }
            Some(Ok(gone)) => gone,
            None => false,
        }
    }

    /// Until the connection ends.
    async fn session(&self, line: &Line, desk: &Desk) -> Result<std::convert::Infallible> {
        line.reserve().await;
        let rights = self.connect(line, Shown::Nothing).await?.rights;
        if !rights.create && !rights.owner && self.forget_left_over(desk) {
            return std::future::pending().await;
        }
        let mut changed = self.book.subscribe();
        let mut relay = self.relay.clone();
        let mut followed = None;
        let mut told: Told = Default::default();
        loop {
            changed.borrow_and_update();
            let rooms = self.book.rooms_at(&desk.id);
            if followed.as_ref() != Some(&rooms) {
                self.refresh(line, &desk.id).await?;
                followed = Some(rooms);
            }
            self.tell_relay(line, &desk.id, &mut told).await?;
            tokio::select! {
                e = line.ended() => return Err(e),
                _ = changed.changed() => {}
                Ok(()) = relay.changed() => {}
                _ = self.book.wanted(&desk.id, || line.has_reserve()) => {
                    // One missing document often leaves several others hanging.
                    sleep(Duration::from_millis(500)).await;
                    self.refresh(line, &desk.id).await?;
                }
            }
        }
    }

    /// Asks for everything that is newer than what this device has of all rooms there, and has the changes told from now
    /// on. Returns the invites with which somebody has joined, as the front desk knows it.
    async fn refresh(&self, line: &Line, desk: &Id) -> Result<BTreeMap<Id, BTreeSet<Id>>> {
        let rooms = self.book.snapshot();
        let there = || rooms.rooms().filter(|r| r.desk().id == *desk);
        let have = |r: &Room| {
            let [room, rules, members] = r.versions();
            let have = json!({"room": room, "rules": rules, "members": members, "open": r.open_hash()});
            (r.id().to_string(), have)
        };
        let have: serde_json::Map<String, Value> = there().map(have).collect();
        #[derive(Deserialize)]
        struct Answer {
            rooms: BTreeMap<Id, Option<Newer>>,
        }
        let asked = json!({"version": env!("CARGO_PKG_VERSION"), "have": have});
        let mut answer: Answer = line.ask("rooms", asked).await?;
        let mut joined = BTreeMap::new();
        for room in there() {
            let id = room.id();
            let newer = answer.rooms.remove(&id).flatten();
            self.book.set_closed(desk, id, newer.is_none());
            let Some(Newer { docs, open }) = newer else {
                continue;
            };
            let known: BTreeSet<Id> = match open {
                true => {
                    let joins = docs.iter().filter_map(|d| d.open_as::<Join>().ok());
                    joins.map(|j| j.content().invite).collect()
                }
                false => room
                    .invites()
                    .filter_map(|(_, join)| Some(join?.content().invite))
                    .collect(),
            };
            joined.insert(id, known);
            for doc in docs.iter().filter(|d| room_of(d) == Some(id)) {
                self.book.take(doc, None, From::Desk(*desk));
            }
        }
        Ok(joined)
    }

    /// Says in each room at which relay this device is, so that only its members can read it.
    async fn tell_relay(&self, line: &Line, desk: &Id, told: &mut Told) -> Result<()> {
        let url = self.relay.borrow().as_ref().map(|home| home.url.to_string());
        let rooms = self.book.snapshot();
        let there = rooms.rooms().filter(|r| r.desk().id == *desk);
        let secrets: Vec<_> = there
            .filter_map(|r| Some((r.id(), r.current_secret()?)))
            .collect();
        let new = (url, secrets.iter().map(|(room, s)| (*room, s.id())).collect());
        if new == *told || (new.0.is_none() && told.0.is_none()) || !line.has_reserve() {
            return Ok(());
        }
        let seal = |(room, secret): &(Id, &alan_core::RoomSecret)| {
            let url = new.0.as_ref()?;
            let sealed = secret.seal(Kind::Relay, Some(&self.book.me), unix_now(), url, &mut fill);
            Some((room.to_string(), Value::from(sealed.ok()?)))
        };
        let at: serde_json::Map<String, Value> = secrets.iter().filter_map(seal).collect();
        match line.ask::<Value>("relay", json!({"at": at})).await {
            Err(e @ DeskError::Down(_)) => return Err(e),
            Err(e) => info!("the front desk does not pass on the relay: {e}"),
            Ok(_) => {}
        }
        *told = new;
        Ok(())
    }

    /// Builds documents on the newest state, publishes them, and then accepts them here. If somebody else was
    /// faster, builds them again on top of theirs. If the front desk refuses them, builds them again without the joins
    /// that it does not know: with one that it finds wrong, anybody who holds an invite could stop every change.
    pub async fn change(
        &self,
        room: &Id,
        build: impl Fn(&Rooms, &dyn Signer, u64) -> std::result::Result<Vec<Envelope>, Refused>,
    ) -> Result<()> {
        let line = self.line_of(room)?;
        let _one = line.changing.lock().await;
        let hello = self.connect(&line, Shown::Nothing).await?;
        let signer = self.book.signer(room);
        let mut result = Err(DeskError::Conflict(None));
        let mut unwanted = BTreeSet::new();
        for _ in 0..TRIES {
            let known = self.refresh(&line, &hello.desk).await?;
            let known = known.get(room).cloned().unwrap_or_default();
            let rooms = self.book.snapshot();
            let joined = rooms.room(room).into_iter().flat_map(Room::joined);
            let joined = joined.map(|j| j.invite);
            let unknown: BTreeSet<Id> = joined.filter(|invite| !known.contains(invite)).collect();
            let rooms = rooms.without_joins(room, unwanted.clone());
            let documents = build(&rooms, &*signer, unix_now())?;
            result = self.publish(&line, &hello.desk, &documents).await;
            match &result {
                Err(DeskError::Conflict(current)) => {
                    if let Some(current) = current {
                        send_newer(&line, &rooms, room, current).await;
                    }
                    sleep(random_ms(50, 500)).await;
                }
                Err(DeskError::Refused { .. }) if !unknown.is_subset(&unwanted) => unwanted = unknown,
                _ => return result,
            }
        }
        result
    }

    async fn publish(&self, line: &Line, desk: &Id, documents: &[Envelope]) -> Result<()> {
        for document in documents {
            line.ask::<Value>("put", json!({"doc": document})).await?;
            match self.book.accept(document, From::Desk(*desk)) {
                // The next change can be here before the answer to this one.
                Ok(_) | Err(Refused::Older) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// Writes joins into the member lists and renews them, where this device may.
    pub async fn do_duties(&self) {
        let mut changed = self.book.subscribe();
        loop {
            changed.borrow_and_update();
            for room in self.book.room_ids() {
                if !self.has_duty(&room) {
                    continue;
                }
                // Another admin may be about to do the same.
                sleep(random_ms(500, 3000)).await;
                if !self.has_duty(&room) {
                    continue;
                }
                let done = self
                    .change(&room, |rooms, signer, now| {
                        if let Some(list) = rooms.merge_joins(&room, signer, now, &mut fill)? {
                            return Ok(vec![list]);
                        }
                        match rooms.renewal_due(&room, now) {
                            true => Ok(vec![rooms.renew(&room, signer, now, &mut fill)?]),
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
        let usable = |line: Arc<Line>| line.hello().is_some() && line.has_reserve();
        if self.book.is_closed(room) || !self.line_of(room).is_ok_and(usable) {
            return false;
        }
        let signer = self.book.signer(room);
        let rooms = self.book.snapshot();
        let Some(known) = rooms.room(room) else {
            return false;
        };
        let now = unix_now();
        let joins = || matches!(rooms.merge_joins(room, &*signer, now, &mut fill), Ok(Some(_)));
        rooms.may(known, &signer.id(), Right::SignMembers) && (rooms.renewal_due(room, now) || joins())
    }
}

/// Dropped when a front desk is no longer followed.
struct Said<'a>(&'a Book, Id);

impl Drop for Said<'_> {
    fn drop(&mut self) {
        self.0.forget_online(&self.1);
    }
}

fn hear(book: &Book, desk: &Id, news: News) {
    match news {
        News::Doc { room, doc } => book.take(&doc, Some(&room), From::Desk(*desk)),
        News::Online { room, at } => book.set_online(desk, room, at),
        News::Closed { room } => {
            info!("the front desk has closed a room for this device");
            book.set_closed(desk, room, true);
        }
        News::Rights(_) => {}
    }
}

/// If this device knows newer rules or a newer list than the front desk, for example from another member while the front
/// desk was away, that one needs them first.
async fn send_newer(line: &Line, rooms: &Rooms, room: &Id, current: &Envelope) {
    let Some(known) = rooms.room(room) else { return };
    let documents = known.documents();
    for document in documents
        .iter()
        .filter(|d| d.kind == current.kind && *d != current)
    {
        // It keeps what it has if that is newer.
        let _ = line.ask::<Value>("put", json!({"doc": document})).await;
    }
}
