//! A bus of the test's own.

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use paranoid_dbus::{Address, Bus, Call, News};

/// Far longer than anything here takes.
pub(crate) const PATIENCE: Duration = Duration::from_secs(20);

/// A real bus with nobody on it, ended with the test.
pub(crate) struct Daemon {
    child: Child,
    pub(crate) address: String,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.child.kill().unwrap_or_default();
        self.child.wait().map(drop).unwrap_or_default();
    }
}

impl Daemon {
    pub(crate) fn new() -> Self {
        let mut child = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon runs");
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
        assert!(!address.is_empty(), "dbus-daemon ended at once: what it says is above");
        Self { child, address: address.trim().to_owned() }
    }

    pub(crate) fn place(&self) -> Address {
        Address::parse(self.address.as_ref(), None).unwrap()
    }

    /// A program on the bus, and what it hears.
    pub(crate) fn join(&self) -> (Bus, Receiver<News>) {
        let (tell, news) = channel();
        let bus = Bus::connect(&self.place(), move |news| tell.send(news).unwrap_or_default());
        (bus.unwrap(), news)
    }

    /// `gdbus` at the other end of the bus: `GLib`'s own D-Bus.
    pub(crate) fn gdbus(&self, args: &[&str]) -> Command {
        let mut command = Command::new("gdbus");
        command.env("DBUS_SESSION_BUS_ADDRESS", &self.address).args(args);
        command
    }

    /// What it says, and whether it was content.
    pub(crate) fn asked(&self, args: &[&str]) -> (bool, String) {
        let output = self.gdbus(args).output().expect("gdbus runs");
        let said = [output.stdout, output.stderr].concat();
        (output.status.success(), String::from_utf8(said).unwrap().trim().to_owned())
    }
}

/// A method of the bus itself.
pub(crate) fn of_bus(method: &str) -> Call<'_> {
    let (destination, path) = ("org.freedesktop.DBus", "/org/freedesktop/DBus");
    Call { destination, path, interface: destination, method }
}
