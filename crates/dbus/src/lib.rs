//! D-Bus, by which the programs of a Linux desktop talk to each other: calls and their answers, signals, and
//! objects that others can call. Without `unsafe`, without a C library and without an async runtime.
//!
//! ```no_run
//! use std::time::Duration;
//! use paranoid_dbus::{Address, Bus, Call, Value};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let address = Address::session().ok_or("there is no session")?;
//! let bus = Bus::connect(&address, |_news| {})?;
//! let saver = Call {
//!     destination: "org.freedesktop.ScreenSaver",
//!     path: "/org/freedesktop/ScreenSaver",
//!     interface: "org.freedesktop.ScreenSaver",
//!     method: "Inhibit",
//! };
//! let body = vec![Value::text("Capstan"), Value::text("Playing a film")];
//! let cookie = bus.call(saver, body, Some(Duration::from_secs(5)))?;
//! # Ok(())
//! # }
//! ```
//!
//! **What comes from the bus** is read with limits on size, depth and count, and never panics, whatever was sent.
//! **What goes to it** is looked at first: the bus ends the connection of whoever sends something malformed, so that is
//! an error here and is not sent.

mod address;
mod bus;
mod error;
mod message;
pub mod names;
mod rule;
mod service;
mod value;
mod wire;

pub use address::Address;
pub use bus::{Asked, Bus, Call, Exported, Following, News, Own, Owned};
pub use error::{Invalid, Refused};
pub use message::{
    Broken, Decoder, Encoded, FILES_MAX, MESSAGE_MAX, Message, MessageKind, Sent, Wishes,
};
pub use rule::Rule;
pub use service::{Interface, Method, Property, SignalKind};
pub use value::{File, Type, Value, signature_of};
