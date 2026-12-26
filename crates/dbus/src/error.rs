//! What can go wrong.

use std::fmt;

/// Why something is not sent: the bus would end the connection over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// No object's path.
    Path,
    /// No name of an interface or an error.
    Interface,
    /// No name of a method or signal.
    Member,
    /// No name of a program on the bus.
    BusName,
    /// A text with a NUL in it.
    Text,
    /// No types, too many of them, or a struct without anything in it.
    Signature,
    /// An array with values of another type than it says.
    Mixed,
    /// More than 64 values within each other.
    TooDeep,
    /// Larger than a message may be.
    TooLong,
    /// More files than go with a message, or a bus that takes none.
    Files,
    /// Not what the interface says of this method, signal or property.
    Undeclared,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Path => "this is no path of an object",
            Self::Interface => "this is no name of an interface",
            Self::Member => "this is no name of a method or signal",
            Self::BusName => "this is no name on the bus",
            Self::Text => "a text has a NUL in it",
            Self::Signature => "these are no types",
            Self::Mixed => "an array has something else in it than it says",
            Self::TooDeep => "the values are too deep in each other",
            Self::TooLong => "the message is too long",
            Self::Files => "these files cannot be sent",
            Self::Undeclared => "the interface says otherwise",
        })
    }
}

impl std::error::Error for Invalid {}

/// Why a call has no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// The error's name, such as `org.freedesktop.UDisks2.Error.DeviceBusy`. Empty if none was sent: it took too
    /// long, the connection ended, or the call was none that can be sent.
    pub name: String,
    /// What it says, for the user.
    pub text: String,
}

impl Refused {
    pub(crate) fn here(text: impl fmt::Display) -> Self {
        Self { name: String::new(), text: text.to_string() }
    }

    pub(crate) fn ended() -> Self {
        Self::here("The message bus has gone away")
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Refused {}

impl From<Invalid> for Refused {
    fn from(why: Invalid) -> Self {
        Self::here(why)
    }
}
