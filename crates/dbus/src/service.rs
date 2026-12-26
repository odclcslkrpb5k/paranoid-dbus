//! Objects of this program that others may call, and what is answered for them here: what they are, their
//! properties, and calls that they do not have.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use crate::error::{Invalid, Refused};
use crate::message::Message;
use crate::names;
use crate::value::{Type, Value, signature_of};

/// What an interface has. Written down once, as a constant: calls are held against it before the
/// program hears of them, and others are told of it when they ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interface {
    pub name: &'static str,
    pub methods: &'static [Method],
    pub signals: &'static [SignalKind],
    pub properties: &'static [Property],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Method {
    pub name: &'static str,
    /// The signature of what it is given.
    pub takes: &'static str,
    /// The signature of its answer.
    pub gives: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignalKind {
    pub name: &'static str,
    /// The signature of what it says.
    pub says: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Property {
    pub name: &'static str,
    /// The signature of its value.
    pub kind: &'static str,
    /// Others may ask to change it.
    pub is_writable: bool,
}

/// The interfaces of the specification that every object has.
pub(crate) const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Whether anybody is there.
const PEER: &str = "org.freedesktop.DBus.Peer";
/// What there is to call.
const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";

/// What every object has, for whoever asks what it has.
const STANDARD: &str = "<interface name=\"org.freedesktop.DBus.Peer\"><method name=\"Ping\"/>\
<method name=\"GetMachineId\"><arg type=\"s\" direction=\"out\"/></method></interface>\
<interface name=\"org.freedesktop.DBus.Introspectable\"><method name=\"Introspect\">\
<arg type=\"s\" direction=\"out\"/></method></interface>\
<interface name=\"org.freedesktop.DBus.Properties\"><method name=\"Get\">\
<arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/><arg type=\"v\" direction=\"out\"/></method>\
<method name=\"GetAll\"><arg type=\"s\" direction=\"in\"/><arg type=\"a{sv}\" direction=\"out\"/></method>\
<method name=\"Set\"><arg type=\"s\" direction=\"in\"/><arg type=\"s\" direction=\"in\"/>\
<arg type=\"v\" direction=\"in\"/></method>\
<signal name=\"PropertiesChanged\"><arg type=\"s\"/><arg type=\"a{sv}\"/><arg type=\"as\"/></signal></interface>";

/// An error of the specification.
pub(crate) fn refused(name: &str, text: String) -> Refused {
    Refused { name: format!("org.freedesktop.DBus.Error.{name}"), text }
}

/// An object, and the values of its properties.
#[derive(Debug)]
struct Object {
    interfaces: &'static [Interface],
    /// By interface and name.
    values: HashMap<(&'static str, &'static str), Value>,
}

/// All of a program's objects, by their paths.
#[derive(Debug, Default)]
pub(crate) struct Objects(BTreeMap<String, Object>);

/// What becomes of a call.
#[derive(Debug, PartialEq)]
pub(crate) enum Found {
    /// This is the answer.
    Answer(Result<Vec<Value>, Refused>),
    /// The program is to answer, with values of these types.
    Ask(&'static str),
}

fn check(interface: &Interface) -> Result<(), Invalid> {
    if !names::is_interface(interface.name) {
        return Err(Invalid::Interface);
    }
    let methods = interface.methods.iter().flat_map(|m| [(m.name, m.takes), (m.name, m.gives)]);
    let signals = interface.signals.iter().map(|signal| (signal.name, signal.says));
    let properties = interface.properties.iter().map(|property| (property.name, property.kind));
    for (name, signature) in methods.chain(signals).chain(properties) {
        if !names::is_member(name) {
            return Err(Invalid::Member);
        }
        Type::parse_all(signature).ok_or(Invalid::Signature)?;
    }
    let is_one =
        |property: &Property| Type::parse_all(property.kind).is_some_and(|types| types.len() == 1);
    if interface.properties.iter().all(is_one) { Ok(()) } else { Err(Invalid::Signature) }
}

impl Object {
    fn interface(&self, name: &str) -> Option<&'static Interface> {
        self.interfaces.iter().find(|interface| interface.name == name)
    }

    fn property(&self, interface: &str, name: &str) -> Result<&'static Property, Refused> {
        let known = self.interface(interface).ok_or_else(|| {
            refused("UnknownInterface", format!("There is no interface {interface} here"))
        })?;
        known.properties.iter().find(|property| property.name == name).ok_or_else(|| {
            refused("UnknownProperty", format!("{interface} has no property {name}"))
        })
    }

    /// The properties of an interface, or of all without a name.
    fn all(&self, interface: &str) -> Result<Value, Refused> {
        if !interface.is_empty() && self.interface(interface).is_none() {
            let text = format!("There is no interface {interface} here");
            return Err(refused("UnknownInterface", text));
        }
        let wanted =
            |&(&(of, _), _): &(&(&str, &str), &Value)| interface.is_empty() || of == interface;
        let values = self.values.iter().filter(wanted);
        Ok(Value::options(values.map(|(&(_, name), value)| (name, value.clone()))))
    }

    fn about_properties(&self, call: &Message) -> Found {
        let text = |at: usize| call.body.get(at).and_then(Value::as_text).unwrap_or_default();
        let answer = match (&*call.member, &*signature_of(&call.body)) {
            ("GetAll", "s") => self.all(text(0)).map(|all| vec![all]),
            ("Get", "ss") => self.property(text(0), text(1)).and_then(|property| {
                let value = self
                    .values
                    .iter()
                    .find(|&(&(of, name), _)| of == text(0) && name == property.name);
                let missing = || refused("Failed", format!("{} has no value", property.name));
                Ok(vec![value.ok_or_else(missing)?.1.clone().variant()])
            }),
            ("Set", "ssv") => match self.property(text(0), text(1)) {
                Err(why) => Err(why),
                Ok(property) if !property.is_writable => {
                    let text = format!("{} cannot be changed", property.name);
                    Err(refused("PropertyReadOnly", text))
                }
                Ok(property) => {
                    let Some(Value::Variant(value)) = call.body.get(2) else {
                        return Found::Answer(Err(arguments(call, "ssv")));
                    };
                    if value.kind().to_string() == property.kind {
                        return Found::Ask("");
                    }
                    Err(arguments(call, property.kind))
                }
            },
            ("Get", _) => Err(arguments(call, "ss")),
            ("GetAll", _) => Err(arguments(call, "s")),
            ("Set", _) => Err(arguments(call, "ssv")),
            _ => Err(no_method(call)),
        };
        Found::Answer(answer)
    }

    fn method(&self, call: &Message) -> Found {
        // A call need not say of which interface it is.
        let named =
            |interface: &&Interface| call.interface.is_empty() || interface.name == call.interface;
        let mut interfaces = self.interfaces.iter().filter(named).peekable();
        if interfaces.peek().is_none() {
            let text = format!("There is no interface {} here", call.interface);
            return Found::Answer(Err(refused("UnknownInterface", text)));
        }
        let mut methods = interfaces.flat_map(|interface| interface.methods);
        match methods.find(|method| method.name == call.member) {
            None => Found::Answer(Err(no_method(call))),
            Some(method) if signature_of(&call.body) == method.takes => Found::Ask(method.gives),
            Some(method) => Found::Answer(Err(arguments(call, method.takes))),
        }
    }
}

fn no_method(call: &Message) -> Refused {
    refused("UnknownMethod", format!("There is no method {} here", call.member))
}

fn arguments(call: &Message, takes: &str) -> Refused {
    let got = signature_of(&call.body);
    refused("InvalidArgs", format!("{} takes \"{takes}\", and not \"{got}\"", call.member))
}

impl Objects {
    /// Adds an object, with a value for each of its properties.
    pub(crate) fn add(
        &mut self,
        path: &str,
        interfaces: &'static [Interface],
        values: &[(&str, &str, Value)],
    ) -> Result<(), Invalid> {
        if !names::is_path(path) {
            return Err(Invalid::Path);
        }
        interfaces.iter().try_for_each(check)?;
        let mut object = Object { interfaces, values: HashMap::new() };
        for (interface, name, value) in values {
            object.put(interface, name, value.clone())?;
        }
        let count: usize = interfaces.iter().map(|interface| interface.properties.len()).sum();
        if object.values.len() != count || self.0.contains_key(path) {
            return Err(Invalid::Undeclared);
        }
        self.0.insert(path.to_owned(), object);
        Ok(())
    }

    pub(crate) fn remove(&mut self, path: &str) {
        self.0.remove(path);
    }

    /// Changes a property. Whether that is news.
    pub(crate) fn set(
        &mut self,
        path: &str,
        (interface, name): (&str, &str),
        value: Value,
    ) -> Result<bool, Invalid> {
        let object = self.0.get_mut(path).ok_or(Invalid::Undeclared)?;
        object.put(interface, name, value)
    }

    /// Whether an object has such a signal.
    pub(crate) fn may_say(&self, path: &str, interface: &str, name: &str, says: &str) -> bool {
        let known = self.0.get(path).and_then(|object| object.interface(interface));
        let mut signals = known.into_iter().flat_map(|interface| interface.signals);
        signals.any(|signal| signal.name == name && signal.says == says)
    }

    /// What there is below a path: the next part of each one's.
    fn children(&self, path: &str) -> BTreeSet<&str> {
        let top = if path == "/" { "" } else { path };
        let below = self.0.keys().filter_map(|other| other.strip_prefix(top)?.strip_prefix('/'));
        below.filter_map(|rest| rest.split('/').next()).filter(|part| !part.is_empty()).collect()
    }

    /// What an object has, as the specification wants it told. None where there is neither one nor any below.
    fn introspect(&self, path: &str) -> Option<String> {
        let (object, children) = (self.0.get(path), self.children(path));
        if object.is_none() && children.is_empty() {
            return None;
        }
        // Names and types were looked at: none has a sign that means something here.
        let mut out = String::from("<node>");
        for interface in object.into_iter().flat_map(|object| object.interfaces) {
            write_interface(&mut out, interface);
        }
        if object.is_some() {
            out.push_str(STANDARD);
        }
        for child in children {
            put(&mut out, format_args!("<node name=\"{child}\"/>"));
        }
        out.push_str("</node>");
        Some(out)
    }

    /// Finds what becomes of a call.
    pub(crate) fn find(&self, call: &Message) -> Found {
        let is_bare = call.body.is_empty();
        match (&*call.interface, &*call.member) {
            (PEER, "Ping") if is_bare => return Found::Answer(Ok(Vec::new())),
            (PEER, "GetMachineId") if is_bare => {
                return Found::Answer(machine().map(|id| vec![Value::Text(id)]));
            }
            (INTROSPECTABLE, "Introspect") if is_bare => {
                if let Some(text) = self.introspect(&call.path) {
                    return Found::Answer(Ok(vec![Value::Text(text)]));
                }
            }
            (PEER | INTROSPECTABLE, _) => return Found::Answer(Err(no_method(call))),
            _ => {}
        }
        let Some(object) = self.0.get(&call.path) else {
            let text = format!("There is no object {}", call.path);
            return Found::Answer(Err(refused("UnknownObject", text)));
        };
        if call.interface == PROPERTIES {
            object.about_properties(call)
        } else {
            object.method(call)
        }
    }
}

impl Object {
    fn put(&mut self, interface: &str, name: &str, value: Value) -> Result<bool, Invalid> {
        let known = self.interface(interface).ok_or(Invalid::Undeclared)?;
        let property = known.properties.iter().find(|property| property.name == name);
        let property = property.ok_or(Invalid::Undeclared)?;
        if value.kind().to_string() != property.kind {
            return Err(Invalid::Undeclared);
        }
        // One that cannot be written would end the connection when somebody asks for it.
        crate::value::Writer::default().put(&value)?;
        let place = (known.name, property.name);
        let is_news = self.values.get(&place) != Some(&value);
        self.values.insert(place, value);
        Ok(is_news)
    }
}

fn put(out: &mut String, what: std::fmt::Arguments<'_>) {
    // Writing to a text does not fail.
    out.write_fmt(what).unwrap_or_default();
}

fn write_interface(out: &mut String, interface: &Interface) {
    let kinds = |signature: &str| Type::parse_all(signature).unwrap_or_default();
    put(out, format_args!("<interface name=\"{}\">", interface.name));
    for Method { name, takes, gives } in interface.methods {
        put(out, format_args!("<method name=\"{name}\">"));
        for (signature, direction) in [(takes, "in"), (gives, "out")] {
            for kind in kinds(signature) {
                put(out, format_args!("<arg type=\"{kind}\" direction=\"{direction}\"/>"));
            }
        }
        out.push_str("</method>");
    }
    for SignalKind { name, says } in interface.signals {
        put(out, format_args!("<signal name=\"{name}\">"));
        for kind in kinds(says) {
            put(out, format_args!("<arg type=\"{kind}\"/>"));
        }
        out.push_str("</signal>");
    }
    for Property { name, kind, is_writable } in interface.properties {
        let access = if *is_writable { "readwrite" } else { "read" };
        put(out, format_args!("<property name=\"{name}\" type=\"{kind}\" access=\"{access}\"/>"));
    }
    out.push_str("</interface>");
}

/// The number of this machine.
fn machine() -> Result<String, Refused> {
    let read = |path: &str| std::fs::read_to_string(path).ok();
    let id = read("/etc/machine-id").or_else(|| read("/var/lib/dbus/machine-id"));
    let id = id.map(|id| id.trim().to_owned()).filter(|id| id.len() == 32);
    id.ok_or_else(|| refused("Failed", String::from("This machine has no number")))
}
