//! Which signals to hear.

use std::fmt;
use std::str::FromStr;

use crate::error::Invalid;
use crate::message::Message;
use crate::names;
use crate::value::Value;

/// The bus itself, as a sender and as whom to call.
pub(crate) const BUS: &str = "org.freedesktop.DBus";

/// The highest number of an argument that the bus looks at.
const ARGUMENT_MAX: u8 = 63;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Where {
    #[default]
    Anywhere,
    At(String),
    /// There, and below it.
    Below(String),
}

/// Signals that fit all that is said here. It says nothing at first, which every signal fits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct Rule {
    sender: Option<String>,
    interface: Option<String>,
    member: Option<String>,
    place: Where,
    /// Texts, by their number in the signal.
    arguments: Vec<(u8, String)>,
    /// The first argument is this name, or begins with it and a dot.
    first_below: Option<String>,
}

impl Rule {
    pub fn new() -> Self {
        Self::default()
    }

    /// From this program, by whichever name.
    pub fn sender(mut self, name: &str) -> Self {
        self.sender = Some(name.to_owned());
        self
    }

    pub fn interface(mut self, name: &str) -> Self {
        self.interface = Some(name.to_owned());
        self
    }

    pub fn member(mut self, name: &str) -> Self {
        self.member = Some(name.to_owned());
        self
    }

    /// Of this object.
    pub fn path(mut self, path: &str) -> Self {
        self.place = Where::At(path.to_owned());
        self
    }

    /// Of this object and all below it.
    pub fn below(mut self, path: &str) -> Self {
        self.place = Where::Below(path.to_owned());
        self
    }

    /// With this text as the argument of this number, from 0.
    pub fn argument(mut self, number: u8, text: &str) -> Self {
        self.arguments.push((number, text.to_owned()));
        self
    }

    /// With this name as the first argument, or one that begins with it and a dot.
    pub fn first_below(mut self, name: &str) -> Self {
        self.first_below = Some(name.to_owned());
        self
    }

    pub(crate) fn sent_by(&self) -> Option<&str> {
        self.sender.as_deref()
    }

    pub(crate) fn check(&self) -> Result<(), Invalid> {
        let is_so = |text: &Option<String>, is_one: fn(&str) -> bool, why: Invalid| {
            text.as_deref().is_none_or(is_one).then_some(()).ok_or(why)
        };
        is_so(&self.sender, names::is_bus_name, Invalid::BusName)?;
        is_so(&self.interface, names::is_interface, Invalid::Interface)?;
        is_so(&self.member, names::is_member, Invalid::Member)?;
        let is_name = |text: &str| names::is_member(text) || names::is_bus_name(text);
        is_so(&self.first_below, is_name, Invalid::BusName)?;
        if let Where::At(path) | Where::Below(path) = &self.place
            && !names::is_path(path)
        {
            return Err(Invalid::Path);
        }
        let is_bad = |(number, text): &(u8, String)| *number > ARGUMENT_MAX || text.contains('\0');
        if self.arguments.iter().any(is_bad) { Err(Invalid::Text) } else { Ok(()) }
    }

    /// Whether a signal fits. `owner`: the name that the bus gave to whoever has another.
    pub(crate) fn fits(&self, signal: &Message, owner: impl Fn(&str) -> Option<String>) -> bool {
        let is_sender = |name: &str| {
            signal.sender == name || owner(name).is_some_and(|owner| owner == signal.sender)
        };
        let is_place = match &self.place {
            Where::Anywhere => true,
            Where::At(path) => signal.path == *path,
            Where::Below(path) => is_below(&signal.path, path, '/') || path == "/",
        };
        let text = |number: u8| match signal.body.get(usize::from(number)) {
            Some(Value::Text(text)) => Some(text.as_str()),
            _ => None,
        };
        is_place
            && self.sender.as_deref().is_none_or(is_sender)
            && self.interface.as_ref().is_none_or(|name| signal.interface == *name)
            && self.member.as_ref().is_none_or(|name| signal.member == *name)
            && self.arguments.iter().all(|(number, wanted)| text(*number) == Some(wanted))
            && self
                .first_below
                .as_ref()
                .is_none_or(|name| text(0).is_some_and(|first| is_below(first, name, '.')))
    }
}

/// Whether a name is another, or that with more after a sign.
fn is_below(name: &str, top: &str, sign: char) -> bool {
    name.strip_prefix(top).is_some_and(|rest| rest.is_empty() || rest.starts_with(sign))
}

/// As the bus wants it.
impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("type='signal'")?;
        let mut put = |key: &dyn fmt::Display, value: &str| {
            // An apostrophe ends the quoted part, stands by itself, and begins the next.
            write!(f, ",{key}='{}'", value.replace('\'', "'\\''"))
        };
        for (key, value) in
            [("sender", &self.sender), ("interface", &self.interface), ("member", &self.member)]
        {
            value.as_ref().map_or(Ok(()), |value| put(&key, value))?;
        }
        match &self.place {
            Where::Anywhere => {}
            Where::At(path) => put(&"path", path)?,
            Where::Below(path) => put(&"path_namespace", path)?,
        }
        for (number, text) in &self.arguments {
            put(&format_args!("arg{number}"), text)?;
        }
        self.first_below.as_ref().map_or(Ok(()), |name| put(&"arg0namespace", name))
    }
}

/// From the text that the bus takes: `type='signal',interface='org.freedesktop.UDisks2'`.
impl FromStr for Rule {
    type Err = Invalid;

    fn from_str(text: &str) -> Result<Self, Invalid> {
        let mut rule = Self::new();
        let mut rest = text;
        while !rest.trim_start().is_empty() {
            let (key, after) = rest.split_once('=').ok_or(Invalid::Text)?;
            let (value, after) = unquoted(after)?;
            rest = after;
            rule = match key.trim() {
                "type" if value == "signal" => rule,
                "sender" => rule.sender(&value),
                "interface" => rule.interface(&value),
                "member" => rule.member(&value),
                "path" => rule.path(&value),
                "path_namespace" => rule.below(&value),
                "arg0namespace" => rule.first_below(&value),
                key => {
                    let number = key.strip_prefix("arg").and_then(|number| number.parse().ok());
                    rule.argument(number.ok_or(Invalid::Text)?, &value)
                }
            };
        }
        rule.check()?;
        Ok(rule)
    }
}

/// The value that a text begins with, up to the next comma, and what comes after that.
fn unquoted(text: &str) -> Result<(String, &str), Invalid> {
    let (mut value, mut is_quoted) = (String::new(), false);
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '\'' => is_quoted = !is_quoted,
            ',' if !is_quoted => return Ok((value, letters.as_str())),
            '\\' if !is_quoted && letters.as_str().starts_with('\'') => {
                letters.next();
                value.push('\'');
            }
            letter => value.push(letter),
        }
    }
    if is_quoted { Err(Invalid::Text) } else { Ok((value, "")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{MessageKind, Wishes};

    #[test]
    fn a_rule_is_written_and_read_again() {
        let rule = Rule::new()
            .sender("org.freedesktop.UDisks2")
            .interface("a.b")
            .member("Changed")
            .below("/org")
            .argument(0, "it's, \\ so")
            .argument(12, "")
            .first_below("org.gtk");
        assert_eq!(rule.to_string().parse(), Ok(rule));
        assert_eq!(Rule::new().to_string(), "type='signal'");
        let quoins = "type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',\
                      arg0namespace='org.gtk.vfs'";
        let same = Rule::new().sender(BUS).member("NameOwnerChanged").first_below("org.gtk.vfs");
        assert_eq!(quoins.parse(), Ok(same));
        for bad in
            ["type='error'", "path='a'", "sender", "member='x", "arg64='a'", "eavesdrop='true'"]
        {
            assert!(bad.parse::<Rule>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_signal_fits_only_if_all_does() {
        let signal = Message {
            kind: MessageKind::Signal,
            serial: 1,
            path: "/org/a/b".into(),
            interface: "x.y".into(),
            member: "Z".into(),
            destination: String::new(),
            sender: ":1.5".into(),
            body: vec!["org.gtk.vfs.A".into(), 5_u32.into(), "t".into()],
            wishes: Wishes::ALL,
        };
        let fits =
            |rule: Rule| rule.fits(&signal, |name| (name == "a.owner").then(|| ":1.5".to_owned()));
        for good in [
            Rule::new(),
            Rule::new().sender(":1.5").interface("x.y").member("Z").path("/org/a/b"),
            Rule::new().sender("a.owner").below("/org/a").argument(2, "t"),
            Rule::new().below("/").first_below("org.gtk.vfs"),
        ] {
            assert!(fits(good.clone()), "{good}");
        }
        for bad in [
            Rule::new().sender(":1.6"),
            Rule::new().sender("another.owner"),
            Rule::new().interface("x.z"),
            Rule::new().member("z"),
            Rule::new().path("/org/a"),
            Rule::new().below("/or"),
            Rule::new().argument(1, "5"),
            Rule::new().argument(9, "t"),
            Rule::new().first_below("org.gt"),
        ] {
            assert!(!fits(bad.clone()), "{bad}");
        }
    }
}
