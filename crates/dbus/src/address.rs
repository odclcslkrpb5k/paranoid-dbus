//! Where a bus is.

use std::ffi::{OsStr, OsString};
use std::io::{Error, ErrorKind, Result};
use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::net::{SocketAddr, UnixStream};
use std::path::{Path, PathBuf};

/// Where the system's bus is, unless `DBUS_SYSTEM_BUS_ADDRESS` says otherwise.
const SYSTEM: &str = "/run/dbus/system_bus_socket";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    File(PathBuf),
    /// A socket with a name and no file.
    Name(Vec<u8>),
}

/// Where a bus may be: at the first of these that answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address(Vec<Place>);

/// "%20" and the like as the bytes they stand for. None if it is malformed.
fn unescaped(text: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((&byte, more)) = rest.split_first() {
        rest = more;
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let (digits, more) = more.split_at_checked(2)?;
        let digits = str::from_utf8(digits).ok().filter(|text| !text.starts_with('+'))?;
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
        rest = more;
    }
    Some(bytes)
}

impl Address {
    /// What an address says, such as `unix:path=/run/user/1000/bus`. Sockets of this machine only: others may name
    /// a program to be run, or another machine, where nobody says who we are. None if there is none of these.
    #[must_use]
    pub fn parse(address: &OsStr, runtime: Option<&Path>) -> Option<Self> {
        let place = |one: &[u8]| {
            one.strip_prefix(b"unix:")?.split(|&byte| byte == b',').find_map(|part| {
                let at = part.iter().position(|&byte| byte == b'=')?;
                let (key, value) = part.split_at_checked(at)?;
                let value = unescaped(value.get(1..)?)?;
                match key {
                    b"path" => Some(Place::File(OsString::from_vec(value).into())),
                    b"abstract" => Some(Place::Name(value)),
                    b"runtime" if value == b"yes" => Some(Place::File(runtime?.join("bus"))),
                    _ => None,
                }
            })
        };
        let places = address.as_bytes().split(|&byte| byte == b';').filter_map(place);
        let places: Vec<_> = places.collect();
        (!places.is_empty()).then_some(Self(places))
    }

    /// A socket's file.
    #[must_use]
    pub fn of(path: impl Into<PathBuf>) -> Self {
        Self(vec![Place::File(path.into())])
    }

    /// The bus of the user's session.
    #[must_use]
    pub fn session() -> Option<Self> {
        let get = |name| std::env::var_os(name).filter(|value| !value.is_empty());
        let runtime = get("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|path| path.is_absolute());
        match get("DBUS_SESSION_BUS_ADDRESS") {
            Some(address) => Self::parse(&address, runtime.as_deref()),
            // Where systemd has it.
            None => Some(Self::of(runtime?.join("bus"))),
        }
    }

    /// The bus of the whole machine.
    #[must_use]
    pub fn system() -> Option<Self> {
        match std::env::var_os("DBUS_SYSTEM_BUS_ADDRESS").filter(|value| !value.is_empty()) {
            Some(address) => Self::parse(&address, None),
            None => Some(Self::of(SYSTEM)),
        }
    }

    /// The socket's file, if it has one.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.0.iter().find_map(|place| match place {
            Place::File(path) => Some(&**path),
            Place::Name(_) => None,
        })
    }

    pub(crate) fn connect(&self) -> Result<UnixStream> {
        let mut last = Error::from(ErrorKind::NotFound);
        for place in &self.0 {
            let connected = match place {
                Place::File(path) => UnixStream::connect(path),
                Place::Name(name) => SocketAddr::from_abstract_name(name)
                    .and_then(|address| UnixStream::connect_addr(&address)),
            };
            match connected {
                Ok(stream) => return Ok(stream),
                Err(why) => last = why,
            }
        }
        Err(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_names_sockets_of_this_machine() {
        let read = |text: &str| Address::parse(text.as_ref(), Some(Path::new("/run/me")));
        let file = |path: &str| Place::File(path.into());
        for (text, wanted) in [
            ("unix:path=/run/user/1000/bus", vec![file("/run/user/1000/bus")]),
            ("unix:guid=12,path=/a%20b%2c;unix:path=/c", vec![file("/a b,"), file("/c")]),
            ("tcp:host=x,port=1;unix:abstract=/tmp/%00x", vec![Place::Name(b"/tmp/\0x".to_vec())]),
            ("unix:runtime=yes", vec![file("/run/me/bus")]),
            ("unix:path=/a%2;unix:path=/b", vec![file("/b")]),
        ] {
            assert_eq!(read(text), Some(Address(wanted)), "{text}");
        }
        for none in ["", "unixexec:path=/bin/sh", "autolaunch:", "unix:path=/a%+1", "unix:dir=/x"] {
            assert_eq!(read(none), None, "{none}");
        }
        assert_eq!(Address::parse("unix:runtime=yes".as_ref(), None), None);
        assert_eq!(read("unix:abstract=a;unix:path=/b").unwrap().path(), Some(Path::new("/b")));
    }
}
