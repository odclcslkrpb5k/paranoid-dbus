# From Quoin's `crates/dbus`

`Value`, `Type`, `Message`, `MessageKind`, `Sent`, `Call`, `Refused` and `Bus::call` are as they were. With
`dbus = { package = "paranoid-dbus", git = ..., rev = ... }` the names stay too. A trial on 28af54e changed 33 lines of
`crates/desktop`, and all of its tests of devices, notifications and the system passed (2026-12-26).

| Before | Now |
| --- | --- |
| `Bus::connect(path, \|Option<Message>\|)` | `Bus::connect(&Address::of(path), \|News\|)`: `News::Signal(message)`, and `News::Ended` for `None` |
| `bus.follow("type='signal',...")` | `bus.follow(&Rule::new()...)?.for_good()`. The text works as well: `"...".parse()?` |
| its errors are `base::Error` | `std::io::Error` for `connect`, `Refused` for `follow` |
| `socket_path(address)` | `Address::parse(address, None)`, or `Address::session()` and `Address::system()`, which look at the environment |
| `message.encode()` | the same, with an error if the bus would refuse it: `.encode()?.bytes` |
| `Message { ... }` | one field more: `wishes: Wishes::ALL` |
| `Value::File(number)` | `Value::File(File)`: the file itself |

Better than before without doing anything: a signal that names no sender Quoin asked for, or a forged one, is not heard. That works
only for rules that name a `sender`. Quoin's for drives (`org.gtk.Private.RemoteVolumeMonitor`) name an interface alone, so any
program of the session can still pretend to be asked for a password there: give them the service's name.
