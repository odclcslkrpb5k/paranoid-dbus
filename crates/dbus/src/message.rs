//! D-Bus messages as bytes.

use std::collections::VecDeque;

use crate::error::Invalid;
use crate::names;
use crate::value::{File, Reader, Type, Value, Writer, signature_of};

/// The largest message that is sent or read. The specification allows 128 MiB; all drives of a machine take some
/// 100 KiB, and a notification with a large picture some megabytes.
pub const MESSAGE_MAX: usize = 16 << 20;
/// The most files that go with a message. The kernel takes 253 at once; a program may have some thousand open.
pub const FILES_MAX: usize = 64;
/// The part whose length is always the same.
const START: usize = 16;

/// What a message is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MessageKind {
    Call,
    /// The answer to the call with this number.
    Answer(u32),
    /// The answer to the call with this number, which failed. The error's name.
    Error(u32, String),
    Signal,
}

/// What a call wants besides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wishes {
    /// An answer. Nobody waits for one otherwise.
    pub answer: bool,
    /// That the bus starts the program it is for, if that does not run.
    pub start: bool,
    /// Whoever is called may ask the user for a password first.
    pub ask_user: bool,
}

impl Wishes {
    /// What a call usually wants: all of it.
    pub const ALL: Self = Self { answer: true, start: true, ask_user: true };
    /// The flags of the specification, of which the first two say no.
    const NO_ANSWER: u8 = 1;
    const NO_START: u8 = 2;
    const ASK_USER: u8 = 4;

    fn flags(self) -> u8 {
        [
            (!self.answer, Self::NO_ANSWER),
            (!self.start, Self::NO_START),
            (self.ask_user, Self::ASK_USER),
        ]
        .into_iter()
        .filter(|&(is_so, _)| is_so)
        .fold(0, |flags, (_, flag)| flags | flag)
    }

    const fn of(flags: u8) -> Self {
        Self {
            answer: flags & Self::NO_ANSWER == 0,
            start: flags & Self::NO_START == 0,
            ask_user: flags & Self::ASK_USER != 0,
        }
    }
}

/// A message.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub kind: MessageKind,
    /// Never 0.
    pub serial: u32,
    pub path: String,
    pub interface: String,
    /// The method's or signal's name.
    pub member: String,
    /// Whom it is for. Empty for a signal to all.
    pub destination: String,
    /// The bus writes this, so it is true.
    pub sender: String,
    pub body: Vec<Value>,
    /// Of a call.
    pub wishes: Wishes,
}

/// Bytes that hold a message, or not yet.
#[derive(Clone, Debug, PartialEq)]
pub enum Sent {
    /// It, and the bytes that it took. None for one of a kind that is to be passed over.
    Whole(Option<Message>, usize),
    Incomplete,
    /// This is no D-Bus, or larger than allowed: nothing after it makes sense.
    Broken,
}

/// A message on its way, with the files that go beside it.
#[derive(Clone, Debug)]
pub struct Encoded {
    pub bytes: Vec<u8>,
    pub files: Vec<File>,
}

/// Two texts of the head and what they have to be, by the number of their field.
type Checked<'a> = (u8, &'a str, fn(&str) -> bool, Invalid);

impl Message {
    /// Its bytes.
    ///
    /// # Errors
    /// When the bus would not let it pass.
    pub fn encode(&self) -> Result<Encoded, Invalid> {
        let mut body = Writer::default();
        body.put_all(&self.body)?;
        let signature = signature_of(&self.body);
        let mut fields = Vec::new();
        let mut field = |code: u8, value: Value| {
            fields.push(Value::Struct(vec![Value::Byte(code), value.variant()]));
        };
        let (kind, flags) = match &self.kind {
            MessageKind::Call => (1, self.wishes.flags()),
            MessageKind::Answer(to) => {
                field(5, Value::U32(*to));
                (2, Wishes::NO_ANSWER)
            }
            MessageKind::Error(to, name) => {
                if !names::is_interface(name) {
                    return Err(Invalid::Interface);
                }
                field(5, Value::U32(*to));
                field(4, Value::text(name));
                (3, Wishes::NO_ANSWER)
            }
            MessageKind::Signal => (4, Wishes::NO_ANSWER),
        };
        if !self.path.is_empty() {
            field(1, Value::path(&self.path));
        }
        let texts: [Checked<'_>; 4] = [
            (2, &self.interface, names::is_interface, Invalid::Interface),
            (3, &self.member, names::is_member, Invalid::Member),
            (6, &self.destination, names::is_bus_name, Invalid::BusName),
            (7, &self.sender, names::is_bus_name, Invalid::BusName),
        ];
        for (code, text, is_one, why) in texts {
            if !text.is_empty() {
                is_one(text).then_some(()).ok_or(why)?;
                field(code, Value::text(text));
            }
        }
        self.has_enough()?;
        if !self.body.is_empty() {
            field(8, Value::Signature(signature));
        }
        if !body.files.is_empty() {
            let count = u32::try_from(body.files.len()).map_err(|_many| Invalid::Files)?;
            field(9, Value::U32(count));
        }
        let mut out = Writer::default();
        let length = u32::try_from(body.out.len()).map_err(|_long| Invalid::TooLong)?;
        out.put_all(&[b'l', kind, flags, 1].map(Value::Byte))?;
        out.put(&Value::U32(length))?;
        out.put(&Value::U32(self.serial))?;
        out.put(&Value::Array(Type::Struct(vec![Type::Byte, Type::Variant]).into(), fields))?;
        out.align(8);
        out.out.extend(body.out);
        if out.out.len() > MESSAGE_MAX {
            return Err(Invalid::TooLong);
        }
        if body.files.len() > FILES_MAX {
            return Err(Invalid::Files);
        }
        Ok(Encoded { bytes: out.out, files: body.files })
    }

    /// What each kind must have.
    fn has_enough(&self) -> Result<(), Invalid> {
        let (needs_place, needs_interface) = match self.kind {
            MessageKind::Call => (true, false),
            MessageKind::Signal => (true, true),
            MessageKind::Answer(_) | MessageKind::Error(..) => (false, false),
        };
        if needs_place && self.path.is_empty() {
            Err(Invalid::Path)
        } else if needs_place && self.member.is_empty() {
            Err(Invalid::Member)
        } else if needs_interface && self.interface.is_empty() {
            Err(Invalid::Interface)
        } else {
            Ok(())
        }
    }

    /// Reads the message that `input` starts with. One that comes with files is broken here: see [`Decoder`].
    #[must_use]
    pub fn decode(input: &[u8]) -> Sent {
        decode(input, &[]).0
    }
}

/// Reads messages from bytes and files as they come.
#[derive(Debug, Default)]
pub struct Decoder {
    bytes: Vec<u8>,
    /// The bytes that were read.
    used: usize,
    files: VecDeque<File>,
}

impl Decoder {
    pub fn push(&mut self, bytes: &[u8], files: impl IntoIterator<Item = File>) {
        self.bytes.drain(..self.used);
        self.used = 0;
        self.bytes.extend(bytes);
        self.files.extend(files);
    }

    /// The next message, if there is a whole one. Those of a kind that does not exist yet are passed over.
    ///
    /// # Errors
    /// When what comes is no D-Bus: nothing after it makes sense.
    pub fn read(&mut self) -> Result<Option<Message>, Broken> {
        loop {
            let files = &*self.files.make_contiguous();
            // Files that no message speaks of would be kept for ever.
            if files.len() > FILES_MAX.saturating_mul(2) {
                return Err(Broken);
            }
            let (sent, taken) = decode(self.bytes.get(self.used..).unwrap_or_default(), files);
            match sent {
                Sent::Broken => return Err(Broken),
                Sent::Incomplete => return Ok(None),
                Sent::Whole(message, length) => {
                    self.used = self.used.saturating_add(length);
                    self.files.drain(..taken);
                    if message.is_some() {
                        return Ok(message);
                    }
                }
            }
        }
    }
}

/// What came is no D-Bus, or more than is read here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

/// The message that `input` starts with, and how many of the files are its own.
fn decode(input: &[u8], files: &[File]) -> (Sent, usize) {
    let Some(start) = input.get(..START) else { return (Sent::Incomplete, 0) };
    let Some(length) = whole_length(start) else { return (Sent::Broken, 0) };
    let Some(whole) = input.get(..length) else { return (Sent::Incomplete, 0) };
    read(whole, files).unwrap_or((Sent::Broken, 0))
}

fn is_big(start: &[u8]) -> Option<bool> {
    match start.first()? {
        b'l' => Some(false),
        b'B' => Some(true),
        _ => None,
    }
}

/// How long the message is that starts so. None if it isn't one, or too large.
fn whole_length(start: &[u8]) -> Option<usize> {
    let is_version = start.get(3) == Some(&1);
    let mut lengths = Reader::new(start.get(4..)?, is_big(start)?, &[]);
    let (body, _serial, fields) = (lengths.length()?, lengths.u32()?, lengths.length()?);
    let head = START.checked_add(fields)?.checked_next_multiple_of(8)?;
    let whole = head.checked_add(body)?;
    (is_version && whole <= MESSAGE_MAX).then_some(whole)
}

/// Reads a message whose length is known. None if it is malformed.
fn read(whole: &[u8], files: &[File]) -> Option<(Sent, usize)> {
    let mut reader = Reader::new(whole, is_big(whole)?, &[]);
    let kinds = Type::parse_all("yyyyuua(yv)")?;
    let values: Option<Vec<Value>> = kinds.iter().map(|kind| reader.get(kind, 0)).collect();
    let [_, Value::Byte(kind), Value::Byte(flags), _, _, Value::U32(serial), fields] = &values?[..]
    else {
        return None;
    };
    reader.align(8)?;
    let field = |code: u8| {
        let mut fields = fields.parts().iter().map(Value::parts);
        let [_, Value::Variant(value)] =
            fields.find(|field| field.first() == Some(&Value::Byte(code)))?
        else {
            return None;
        };
        Some(&**value)
    };
    // Each has the type that the specification says, and is what it says it is, or this is no message.
    let text = |code: u8| match (code, field(code)) {
        (_, None) => Some(String::new()),
        // A path was looked at already, as all are.
        (1, Some(Value::Path(text))) | (8, Some(Value::Signature(text))) => Some(text.clone()),
        (2 | 4, Some(Value::Text(text))) if names::is_interface(text) => Some(text.clone()),
        (3, Some(Value::Text(text))) if names::is_member(text) => Some(text.clone()),
        (6 | 7, Some(Value::Text(text))) if names::is_bus_name(text) => Some(text.clone()),
        _ => None,
    };
    let number = |code: u8| match field(code) {
        None => Some(0),
        Some(Value::U32(number)) => Some(*number),
        Some(_) => None,
    };
    let taken = usize::try_from(number(9)?).ok()?;
    let files = files.get(..taken)?;
    let body = body(&mut reader, whole, &text(8)?, files)?;
    let kind = match kind {
        1 => MessageKind::Call,
        2 => MessageKind::Answer(number(5).filter(|&to| to != 0)?),
        3 => MessageKind::Error(
            number(5).filter(|&to| to != 0)?,
            text(4).filter(|name| !name.is_empty())?,
        ),
        4 => MessageKind::Signal,
        0 => return None,
        // One that doesn't exist yet.
        _ => return Some((Sent::Whole(None, whole.len()), taken)),
    };
    let message = Message {
        kind,
        serial: Some(*serial).filter(|&serial| serial != 0)?,
        path: text(1)?,
        interface: text(2)?,
        member: text(3)?,
        destination: text(6)?,
        sender: text(7)?,
        body,
        wishes: Wishes::of(*flags),
    };
    message.has_enough().ok()?;
    Some((Sent::Whole(Some(message), whole.len()), taken))
}

fn body(
    head: &mut Reader<'_>,
    whole: &[u8],
    signature: &str,
    files: &[File],
) -> Option<Vec<Value>> {
    let mut reader = head.with_files(whole, files);
    let kinds = Type::parse_all(signature)?;
    let body: Option<Vec<Value>> = kinds.iter().map(|kind| reader.get(kind, 0)).collect();
    body.filter(|_| reader.is_at_end())
}
