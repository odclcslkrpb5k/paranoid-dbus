//! A connection to a bus.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Write as _;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

use crate::address::Address;
use crate::error::{Invalid, Refused};
use crate::message::{Decoder, Message, MessageKind, Wishes};
use crate::rule::{BUS, Rule};
use crate::service::{Found, Interface, Objects, PROPERTIES, refused};
use crate::value::{Type, Value, signature_of};
use crate::{names, wire};

/// How long the bus itself has for an answer. It is a program on this machine.
const PATIENCE: Duration = Duration::from_secs(5);
/// For a name: never to wait in line. One that comes later is no use to anybody here.
const NO_LINE: u32 = 4;
/// The object that the bus is.
const BUS_PATH: &str = "/org/freedesktop/DBus";

/// What is asked of whom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call<'a> {
    pub destination: &'a str,
    pub path: &'a str,
    /// Empty: the first that has such a method.
    pub interface: &'a str,
    pub method: &'a str,
}

/// What comes without being asked for.
#[derive(Debug)]
pub enum News {
    /// A signal that a rule was given for ([`Bus::follow`]).
    Signal(Message),
    /// Somebody calls an object of ours ([`Bus::export`]).
    Asked(Asked),
    /// Another program has a name now that was ours ([`Bus::own`]).
    NameLost(String),
    /// The connection is over. Nothing comes after this.
    Ended,
}

type Answer = Result<Vec<Value>, Refused>;

enum Then {
    /// Somebody waits.
    Tell(Sender<Answer>),
    Do(Box<dyn FnOnce(Answer) + Send>),
}

/// A call that has no answer yet.
struct Waiting {
    /// Who was called: an answer from anybody else is none.
    called: String,
    /// The answer says who has this name.
    owner_of: Option<String>,
    due: Option<Instant>,
    then: Then,
}

/// What the connection's thread shares with all others.
#[derive(Default)]
struct State {
    is_over: bool,
    waiting: HashMap<u32, Waiting>,
    rules: Vec<(u64, Rule)>,
    last_rule: u64,
    /// The names that rules speak of, with the name that the bus gave to whoever has it now.
    owners: HashMap<String, Option<String>>,
    /// The names that are ours.
    names: HashSet<String>,
    objects: Objects,
}

/// Why a message was not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unsent {
    Invalid(Invalid),
    Ended,
}

impl From<Invalid> for Unsent {
    fn from(why: Invalid) -> Self {
        Self::Invalid(why)
    }
}

impl From<Unsent> for Refused {
    fn from(why: Unsent) -> Self {
        match why {
            Unsent::Invalid(why) => why.into(),
            Unsent::Ended => Self::ended(),
        }
    }
}

struct Shared {
    stream: UnixStream,
    takes_files: bool,
    /// Held while a message is written, so that none is written into another.
    writing: Mutex<()>,
    state: Mutex<State>,
    serial: AtomicU32,
    /// The name that the bus gave us.
    name: OnceLock<String>,
    listener: OnceLock<ThreadId>,
    /// Wakes the connection's thread: something is due sooner than it thinks.
    wake: UnixStream,
}

/// Ends the connection with the last [`Bus`].
struct Handle(Arc<Shared>);

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// A connection to a bus. Copies are the same one, which ends with the last of them.
#[derive(Clone)]
pub struct Bus(Arc<Handle>);

impl fmt::Debug for Bus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bus").field("name", &self.name()).finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Nothing here is left half changed: what panics is the caller's own, and runs without a lock.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// A number for a message, which is never 0.
    fn number(&self) -> u32 {
        loop {
            let number = self.serial.fetch_add(1, Ordering::Relaxed);
            if number != 0 {
                return number;
            }
        }
    }

    fn end(&self) {
        // If it has ended already, so much the better.
        self.stream.shutdown(std::net::Shutdown::Both).unwrap_or_default();
    }

    /// Sends a message. What would end the connection is not sent.
    fn post(&self, message: &Message) -> Result<(), Unsent> {
        let encoded = message.encode()?;
        if !encoded.files.is_empty() && !self.takes_files {
            return Err(Invalid::Files.into());
        }
        let written = {
            let _alone = lock(&self.writing);
            wire::send(&self.stream, &encoded)
        };
        written.map_err(|_gone| {
            // Half a message may be out: nothing after it would make sense.
            self.end();
            Unsent::Ended
        })
    }

    fn message(&self, call: Call<'_>, body: Vec<Value>, wishes: Wishes) -> Message {
        Message {
            kind: MessageKind::Call,
            serial: self.number(),
            path: call.path.to_owned(),
            interface: call.interface.to_owned(),
            member: call.method.to_owned(),
            destination: call.destination.to_owned(),
            sender: String::new(),
            body,
            wishes,
        }
    }

    /// Sends a call whose answer goes to `then`. Its number.
    fn ask(&self, call: &Message, waiting: Waiting) -> Result<u32, Refused> {
        // Before it is sent: the answer may be here before this goes on.
        {
            let mut state = self.state();
            if state.is_over {
                return Err(Refused::ended());
            }
            state.waiting.insert(call.serial, waiting);
        }
        self.post(call).inspect_err(|_why| {
            self.state().waiting.remove(&call.serial);
        })?;
        Ok(call.serial)
    }

    fn call(&self, message: &Message, owner_of: Option<String>, limit: Option<Duration>) -> Answer {
        if self.listener.get() == Some(&thread::current().id()) {
            return Err(Refused::here("Whoever hears the news cannot wait for an answer"));
        }
        let (tell, answer) = channel();
        let (called, then) = (message.destination.clone(), Then::Tell(tell));
        let serial = self.ask(message, Waiting { called, owner_of, due: None, then })?;
        wait(&answer, limit).unwrap_or_else(|why| {
            Err(match why {
                RecvTimeoutError::Disconnected => Refused::ended(),
                RecvTimeoutError::Timeout => {
                    self.state().waiting.remove(&serial);
                    Refused::here("It took too long to answer")
                }
            })
        })
    }

    fn ask_bus(&self, method: &str, body: Vec<Value>) -> Answer {
        self.call(&self.to_bus(method, body, true), None, Some(PATIENCE))
    }

    fn to_bus(&self, method: &str, body: Vec<Value>, answer: bool) -> Message {
        let call = Call { destination: BUS, path: BUS_PATH, interface: BUS, method };
        self.message(call, body, Wishes { answer, ..Wishes::ALL })
    }

    fn reply(&self, to: &Message, answer: Answer) -> Result<(), Unsent> {
        if !to.wishes.answer {
            return Ok(());
        }
        let (kind, body) = match answer {
            Ok(body) => (MessageKind::Answer(to.serial), body),
            Err(why) => (MessageKind::Error(to.serial, why.name), vec![Value::Text(why.text)]),
        };
        self.post(&Message {
            kind,
            serial: self.number(),
            path: String::new(),
            interface: String::new(),
            member: String::new(),
            destination: to.sender.clone(),
            sender: String::new(),
            body,
            wishes: Wishes::ALL,
        })
    }

    fn signal(
        &self,
        to: &str,
        path: &str,
        (interface, member): (&str, &str),
        body: Vec<Value>,
    ) -> Result<(), Unsent> {
        self.post(&Message {
            kind: MessageKind::Signal,
            serial: self.number(),
            path: path.to_owned(),
            interface: interface.to_owned(),
            member: member.to_owned(),
            destination: to.to_owned(),
            sender: String::new(),
            body,
            wishes: Wishes::ALL,
        })
    }
}

fn wait(answer: &Receiver<Answer>, limit: Option<Duration>) -> Result<Answer, RecvTimeoutError> {
    match limit {
        Some(limit) => answer.recv_timeout(limit),
        None => answer.recv().map_err(|_gone| RecvTimeoutError::Disconnected),
    }
}

impl Bus {
    /// Connects to a bus. What comes unasked goes to `news`, one after the other, on a thread of the connection's
    /// own. It may send whatever it likes and must not wait there for an answer, as answers come on the same
    /// thread: [`Bus::call`] refuses that.
    ///
    /// # Errors
    /// If there is no bus, or it won't have us.
    pub fn connect(
        address: &Address,
        news: impl FnMut(News) + Send + 'static,
    ) -> std::io::Result<Self> {
        let stream = address.connect()?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(PATIENCE))?;
        let takes_files = wire::greet(&stream)?;
        stream.set_read_timeout(None)?;
        let (wake, woken) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            stream,
            takes_files,
            writing: Mutex::new(()),
            state: Mutex::default(),
            serial: AtomicU32::new(1),
            name: OnceLock::new(),
            listener: OnceLock::new(),
            wake,
        });
        let theirs = Listener { shared: Arc::clone(&shared), woken, news: Box::new(news) };
        let bus = Self(Arc::new(Handle(shared)));
        thread::Builder::new().name("dbus".to_owned()).spawn(move || theirs.listen())?;
        let answer = bus.shared().ask_bus("Hello", Vec::new());
        let answer = answer.map_err(|why| std::io::Error::other(why.text))?;
        let name = answer.first().and_then(Value::as_text).unwrap_or_default().to_owned();
        bus.shared().name.get_or_init(|| name);
        Ok(bus)
    }

    fn shared(&self) -> &Arc<Shared> {
        &self.0.0
    }

    /// The name that the bus gave us, such as `:1.7`.
    #[must_use]
    pub fn name(&self) -> &str {
        self.shared().name.get().map_or("", |name| name)
    }

    /// Calls a method and waits for its answer: for ever without a `limit`, as the user may be asked
    /// for a password first.
    ///
    /// # Errors
    /// What it was refused with.
    pub fn call(&self, call: Call<'_>, body: Vec<Value>, limit: Option<Duration>) -> Answer {
        self.call_with(call, body, Wishes::ALL, limit)
    }

    /// The same with other wishes: not to start the program, say.
    ///
    /// # Errors
    /// What it was refused with.
    pub fn call_with(
        &self,
        call: Call<'_>,
        body: Vec<Value>,
        wishes: Wishes,
        limit: Option<Duration>,
    ) -> Answer {
        let shared = self.shared();
        let message = shared.message(call, body, wishes);
        if wishes.answer {
            shared.call(&message, None, limit)
        } else {
            shared.post(&message)?;
            Ok(Vec::new())
        }
    }

    /// Calls a method and goes on. `then` gets the answer on the connection's thread, exactly once: also when it
    /// takes too long, when the connection ends, and at once if the call cannot be sent.
    pub fn ask(
        &self,
        call: Call<'_>,
        body: Vec<Value>,
        limit: Option<Duration>,
        then: impl FnOnce(Answer) + Send + 'static,
    ) {
        let shared = self.shared();
        let message = shared.message(call, body, Wishes::ALL);
        // Whoever takes it first calls it, and there is only one.
        let then = Arc::new(Mutex::new(Some(then)));
        let mine = Arc::clone(&then);
        let run = move |answer: Answer| {
            let then = lock(&then).take();
            if let Some(then) = then {
                then(answer);
            }
        };
        let waiting = Waiting {
            called: message.destination.clone(),
            owner_of: None,
            due: limit.and_then(|limit| Instant::now().checked_add(limit)),
            then: Then::Do(Box::new(run)),
        };
        if let Err(why) = shared.ask(&message, waiting) {
            let then = lock(&mine).take();
            if let Some(then) = then {
                then(Err(why));
            }
        } else if limit.is_some() {
            // Full: it has not woken since the last byte, and will.
            (&shared.wake).write_all(&[0]).unwrap_or_default();
        }
    }

    /// Hears the signals that fit a rule, until what this returns is dropped. They come as [`News::Signal`], once
    /// each, however many rules they fit.
    ///
    /// Signals that nobody asked for are passed over. Any program may send one straight to another, whatever
    /// that has asked for, so a rule that names a sender is held against who really sent it.
    ///
    /// # Errors
    /// If the rule is none, or the bus refuses.
    pub fn follow(&self, rule: &Rule) -> Result<Following, Refused> {
        rule.check()?;
        let shared = self.shared();
        if let Some(sender) = rule.sent_by().filter(|name| !names::is_given(name) && *name != BUS) {
            self.watch_owner(sender)?;
        }
        let number = {
            let mut state = shared.state();
            state.last_rule = state.last_rule.saturating_add(1);
            let number = state.last_rule;
            state.rules.push((number, rule.clone()));
            number
        };
        shared.ask_bus("AddMatch", vec![Value::Text(rule.to_string())]).inspect_err(|_why| {
            shared.state().rules.retain(|(other, _)| *other != number);
        })?;
        Ok(Following { shared: Arc::downgrade(shared), number, is_kept: false })
    }

    /// Learns who has a name, now and later.
    fn watch_owner(&self, name: &str) -> Result<(), Refused> {
        let shared = self.shared();
        {
            let mut state = shared.state();
            if state.owners.contains_key(name) {
                return Ok(());
            }
            state.owners.insert(name.to_owned(), None);
        }
        let rule = Rule::new().sender(BUS).interface(BUS).member("NameOwnerChanged");
        let rule = rule.argument(0, name).to_string();
        let watched = shared.ask_bus("AddMatch", vec![Value::Text(rule)]).map(|_done| {
            // First the changes and then what is: in between nothing is missed, as both come in turn. That nobody
            // has it is an answer too.
            let ask = shared.to_bus("GetNameOwner", vec![Value::text(name)], true);
            shared.call(&ask, Some(name.to_owned()), Some(PATIENCE)).map(drop).unwrap_or_default();
        });
        watched.inspect_err(|_why| {
            shared.state().owners.remove(name);
        })
    }

    /// Takes a name on the bus, until what this returns is dropped. Whoever wants this program finds it by that.
    ///
    /// # Errors
    /// If another program has it and `how` does not allow for that, or the bus refuses.
    pub fn own(&self, name: &str, how: Own) -> Result<Owned, Refused> {
        if !names::is_bus_name(name) || names::is_given(name) {
            return Err(Invalid::BusName.into());
        }
        let shared = self.shared();
        let flags = NO_LINE | u32::from(how.may_be_taken) | (u32::from(how.takes_over) << 1);
        shared.state().names.insert(name.to_owned());
        let answer = shared.ask_bus("RequestName", vec![Value::text(name), Value::U32(flags)]);
        // 1: it is ours, and 4: it was before.
        match answer.map(|answer| answer.first().and_then(Value::as_number)) {
            Ok(Some(1 | 4)) => Ok(Owned { shared: Arc::downgrade(shared), name: name.to_owned() }),
            other => {
                shared.state().names.remove(name);
                let taken = || refused("NameHasOwner", format!("Another program is {name}"));
                Err(other.err().unwrap_or_else(taken))
            }
        }
    }

    /// Lets others call an object here, until what this returns is dropped. Calls come as [`News::Asked`], if they
    /// are what the interfaces say. What the object is and what its properties are is answered without the program.
    ///
    /// `values` has one for each property: its interface, its name and that.
    ///
    /// # Errors
    /// When there is an object already, an interface is none, or a value is missing or of another type.
    pub fn export(
        &self,
        path: &str,
        interfaces: &'static [Interface],
        values: &[(&str, &str, Value)],
    ) -> Result<Exported, Invalid> {
        let shared = self.shared();
        shared.state().objects.add(path, interfaces, values)?;
        Ok(Exported { shared: Arc::downgrade(shared), path: path.to_owned() })
    }

    /// Sends a signal to whoever wants to hear it, from an object that need not be exported.
    ///
    /// # Errors
    /// When it cannot be sent.
    pub fn signal(
        &self,
        path: &str,
        interface: &str,
        member: &str,
        body: Vec<Value>,
    ) -> Result<(), Refused> {
        Ok(self.shared().signal("", path, (interface, member), body)?)
    }

    /// Sends a signal to one program.
    ///
    /// # Errors
    /// When it cannot be sent.
    pub fn signal_to(
        &self,
        destination: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: Vec<Value>,
    ) -> Result<(), Refused> {
        Ok(self.shared().signal(destination, path, (interface, member), body)?)
    }
}

/// How a name is taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Own {
    /// From a program that has it and allows that.
    pub takes_over: bool,
    /// Another may take it from us, which [`News::NameLost`] tells.
    pub may_be_taken: bool,
}

/// Signals are heard while this is there.
#[derive(Debug)]
#[must_use = "nothing is heard once this is dropped: `for_good` keeps it"]
pub struct Following {
    shared: Weak<Shared>,
    number: u64,
    is_kept: bool,
}

impl Following {
    /// Goes on for as long as the connection does.
    pub fn for_good(mut self) {
        self.is_kept = true;
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        if self.is_kept {
            return;
        }
        let Some(shared) = self.shared.upgrade() else { return };
        let rule = {
            let mut state = shared.state();
            let at = state.rules.iter().position(|(number, _)| *number == self.number);
            at.map(|at| state.rules.remove(at).1)
        };
        if let Some(rule) = rule {
            let ask = shared.to_bus("RemoveMatch", vec![Value::Text(rule.to_string())], false);
            shared.post(&ask).unwrap_or_default();
        }
    }
}

/// A name is ours while this is there.
#[derive(Debug)]
#[must_use = "the name is given back when this is dropped"]
pub struct Owned {
    shared: Weak<Shared>,
    name: String,
}

impl Drop for Owned {
    fn drop(&mut self) {
        let Some(shared) = self.shared.upgrade() else { return };
        // It may have been lost since.
        let is_ours = shared.state().names.remove(&self.name);
        if is_ours {
            let ask = shared.to_bus("ReleaseName", vec![Value::text(&self.name)], false);
            shared.post(&ask).unwrap_or_default();
        }
    }
}

/// An object is there for others while this is.
#[derive(Debug)]
#[must_use = "the object is gone when this is dropped"]
pub struct Exported {
    shared: Weak<Shared>,
    path: String,
}

impl Exported {
    /// Changes a property, and tells whoever wants to know if that is news.
    ///
    /// # Errors
    /// When there is no such property, or the value is of another type.
    pub fn set(&self, interface: &str, name: &str, value: Value) -> Result<(), Invalid> {
        let Some(shared) = self.shared.upgrade() else { return Ok(()) };
        let is_news = shared.state().objects.set(&self.path, (interface, name), value.clone())?;
        if is_news {
            let changed = Value::options([(name, value)]);
            let none = Value::Array(Type::Text.into(), Vec::new());
            let body = vec![Value::text(interface), changed, none];
            // Without a bus nobody wants to know.
            shared
                .signal("", &self.path, (PROPERTIES, "PropertiesChanged"), body)
                .unwrap_or_default();
        }
        Ok(())
    }

    /// Sends a signal that the interface has.
    ///
    /// # Errors
    /// When it has none like this, or it cannot be sent.
    pub fn signal(&self, interface: &str, name: &str, body: Vec<Value>) -> Result<(), Refused> {
        let shared = self.shared.upgrade().ok_or_else(Refused::ended)?;
        let says = signature_of(&body);
        if !shared.state().objects.may_say(&self.path, interface, name, &says) {
            return Err(Invalid::Undeclared.into());
        }
        Ok(shared.signal("", &self.path, (interface, name), body)?)
    }
}

impl Drop for Exported {
    fn drop(&mut self) {
        if let Some(shared) = self.shared.upgrade() {
            shared.state().objects.remove(&self.path);
        }
    }
}

/// A call to an object of ours. It may be answered later, and from any thread. Dropped without an answer, it is
/// refused: nobody waits in vain.
pub struct Asked {
    /// What was asked: the path, the interface, the method and the values are what the interface says.
    pub call: Message,
    gives: &'static str,
    shared: Weak<Shared>,
    is_answered: bool,
}

impl fmt::Debug for Asked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Asked").field("call", &self.call).finish_non_exhaustive()
    }
}

impl Asked {
    /// If this asks to change a property: its interface, its name and the value, which is of its type. Whoever
    /// agrees changes it by [`Exported::set`] and answers with nothing.
    #[must_use]
    pub fn change(&self) -> Option<(&str, &str, &Value)> {
        if self.call.interface != PROPERTIES {
            return None;
        }
        let [interface, name, Value::Variant(value)] = &self.call.body[..] else { return None };
        Some((interface.as_text()?, name.as_text()?, value))
    }

    /// Answers.
    ///
    /// # Errors
    /// When the answer is not what the interface says, or cannot be sent. Whoever asked is then told that it failed.
    pub fn answer(mut self, body: Vec<Value>) -> Result<(), Invalid> {
        self.is_answered = true;
        let Some(shared) = self.shared.upgrade() else { return Ok(()) };
        let is_right = signature_of(&body) == self.gives;
        let sent = if is_right {
            shared.reply(&self.call, Ok(body))
        } else {
            Err(Invalid::Undeclared.into())
        };
        // Without a bus nobody waits.
        let Err(Unsent::Invalid(why)) = sent else { return Ok(()) };
        let failed = refused("Failed", String::from("The answer was no good"));
        shared.reply(&self.call, Err(failed)).unwrap_or_default();
        Err(why)
    }

    /// Refuses, with the name of an error such as `org.example.Busy`, and what it means in words.
    pub fn refuse(mut self, name: &str, text: &str) {
        self.is_answered = true;
        let is_name = names::is_interface(name);
        let name = if is_name { name } else { "org.freedesktop.DBus.Error.Failed" };
        self.fail(Refused { name: name.to_owned(), text: text.replace('\0', "") });
    }

    fn fail(&self, why: Refused) {
        if let Some(shared) = self.shared.upgrade() {
            shared.reply(&self.call, Err(why)).unwrap_or_default();
        }
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        if !self.is_answered {
            self.fail(refused("Failed", String::from("It was not answered")));
        }
    }
}

/// The connection's thread.
struct Listener {
    shared: Arc<Shared>,
    woken: UnixStream,
    news: Box<dyn FnMut(News) + Send>,
}

impl Listener {
    fn listen(mut self) {
        self.shared.listener.get_or_init(|| thread::current().id());
        let mut decoder = Decoder::default();
        let mut chunk = Vec::new();
        while self.sleep() {
            // Only woken: there is something else to be late with.
            if chunk_is_ready(&self.shared.stream) {
                let Ok(files) = wire::receive(&self.shared.stream, &mut chunk) else { break };
                if chunk.is_empty() {
                    break;
                }
                decoder.push(&chunk, files);
            }
            loop {
                match decoder.read() {
                    Ok(Some(message)) => self.hear(message),
                    Ok(None) => break,
                    Err(_broken) => return self.finish(),
                }
            }
        }
        self.finish();
    }

    /// Waits until something comes, and lets go of what waits too long. False when that cannot be.
    fn sleep(&mut self) -> bool {
        let due = self.expire();
        let limit = due.map(|due| {
            let left = due.saturating_duration_since(Instant::now());
            Timespec {
                tv_sec: i64::try_from(left.as_secs()).unwrap_or(i64::MAX),
                tv_nsec: left.subsec_nanos().into(),
            }
        });
        let mut both = [
            PollFd::new(&self.shared.stream, PollFlags::IN),
            PollFd::new(&self.woken, PollFlags::IN),
        ];
        let slept = poll(&mut both, limit.as_ref());
        let is_woken = !both.iter().skip(1).all(|fd| fd.revents().is_empty());
        if is_woken {
            // Whatever is in it: that it was woken is all there is to know.
            let mut bytes = [0; 64];
            std::io::Read::read(&mut &self.woken, &mut bytes).map(drop).unwrap_or_default();
        }
        matches!(slept, Ok(_) | Err(rustix::io::Errno::INTR))
    }

    /// Tells those whose time is over. When the next one's is.
    fn expire(&mut self) -> Option<Instant> {
        let (late, next) = {
            let mut state = self.shared.state();
            let now = Instant::now();
            let is_late = |waiting: &Waiting| waiting.due.is_some_and(|due| due <= now);
            let late: Vec<_> = state.waiting.extract_if(|_, waiting| is_late(waiting)).collect();
            (late, state.waiting.values().filter_map(|waiting| waiting.due).min())
        };
        for (_, waiting) in late {
            waiting.then.go(Err(Refused::here("It took too long to answer")));
        }
        next
    }

    fn hear(&mut self, message: Message) {
        match message.kind {
            MessageKind::Signal => self.hear_signal(message),
            MessageKind::Answer(to) => {
                let Message { sender, body, .. } = message;
                self.hear_answer(to, &sender, Ok(body));
            }
            MessageKind::Error(to, name) => {
                let text = message.body.first().and_then(Value::as_text).unwrap_or(&name);
                let why = Refused { text: text.to_owned(), name };
                self.hear_answer(to, &message.sender, Err(why));
            }
            MessageKind::Call => self.hear_call(message),
        }
    }

    fn hear_answer(&self, to: u32, sender: &str, answer: Answer) {
        let waiting = {
            let mut state = self.shared.state();
            // Who has a name that a program asked for is not known here. The bus lets no answers pass that nobody
            // waits for, and only one to each call.
            let is_from = |called: &str| {
                called == sender || !(names::is_given(called) || called == BUS) || sender == BUS
            };
            let is_it = state.waiting.get(&to).is_some_and(|waiting| is_from(&waiting.called));
            let waiting = if is_it { state.waiting.remove(&to) } else { None };
            if let Some(name) = waiting.as_ref().and_then(|waiting| waiting.owner_of.clone()) {
                let owner = answer.as_ref().ok().and_then(|body| body.first()?.as_text());
                let owner = owner.map(str::to_owned);
                state.owners.insert(name, owner);
            }
            waiting
        };
        // One that gave up waiting is gone.
        if let Some(waiting) = waiting {
            waiting.then.go(answer);
        }
    }

    fn hear_signal(&mut self, signal: Message) {
        let (is_wanted, lost) = {
            let mut state = self.shared.state();
            let is_bus = signal.sender == BUS && signal.interface == BUS;
            let text = |at: usize| signal.body.get(at).and_then(Value::as_text).unwrap_or_default();
            if is_bus
                && signal.member == "NameOwnerChanged"
                && let Some(owner) = state.owners.get_mut(text(0))
            {
                *owner = Some(text(2)).filter(|owner| !owner.is_empty()).map(str::to_owned);
            }
            let is_lost = is_bus && signal.member == "NameLost" && state.names.remove(text(0));
            let lost = is_lost.then(|| text(0).to_owned());
            let owner = |name: &str| state.owners.get(name).cloned().flatten();
            (state.rules.iter().any(|(_, rule)| rule.fits(&signal, owner)), lost)
        };
        if let Some(name) = lost {
            (self.news)(News::NameLost(name));
        }
        if is_wanted {
            (self.news)(News::Signal(signal));
        }
    }

    fn hear_call(&mut self, call: Message) {
        let found = self.shared.state().objects.find(&call);
        match found {
            Found::Answer(answer) => self.shared.reply(&call, answer).unwrap_or_default(),
            Found::Ask(gives) => {
                let shared = Arc::downgrade(&self.shared);
                (self.news)(News::Asked(Asked { call, gives, shared, is_answered: false }));
            }
        }
    }

    fn finish(mut self) {
        self.release();
        (self.news)(News::Ended);
    }

    /// Whoever waits hears that nothing will come.
    fn release(&self) {
        self.shared.end();
        let waiting = {
            let mut state = self.shared.state();
            state.is_over = true;
            std::mem::take(&mut state.waiting)
        };
        for waiting in waiting.into_values() {
            // After a panic of the program's own there is no calling its functions once more.
            if matches!(waiting.then, Then::Tell(_)) || !thread::panicking() {
                waiting.then.go(Err(Refused::ended()));
            }
        }
    }
}

/// Also when a function of the program's own panics here: nobody waits for ever.
impl Drop for Listener {
    fn drop(&mut self) {
        self.release();
    }
}

fn chunk_is_ready(stream: &UnixStream) -> bool {
    let mut one = [PollFd::new(stream, PollFlags::IN)];
    let now = Timespec { tv_sec: 0, tv_nsec: 0 };
    poll(&mut one, Some(&now)).is_ok_and(|count| count > 0)
}

impl Then {
    fn go(self, answer: Answer) {
        match self {
            // One that gave up waiting is gone.
            Self::Tell(tell) => tell.send(answer).unwrap_or_default(),
            Self::Do(then) => then(answer),
        }
    }
}
