# paranoid-dbus

D-Bus for programs of the Linux desktop, in safe Rust: calls and their answers, signals, and objects that others can call. No
`unsafe`, no C library, no async runtime; one dependency, for system calls. It follows the
[Paranoid standard](https://github.com/odclcslkrpb5k/paranoid-typescript) and its Rust appendix.

```rust,ignore
let bus = Bus::connect(&Address::session().ok_or("no session")?, move |news| {
    tell.send(news).unwrap_or_default();
})?;

// Ask, and wait. `ask` does not wait, and hands the answer to a function.
let answer = bus.call(Call { destination, path, interface, method }, vec!["text".into()], Some(limit))?;

// Hear signals: they come as News::Signal.
bus.follow(&Rule::new().sender("org.freedesktop.login1").member("PrepareForSleep"))?.for_good();

// Be called: calls come as News::Asked, and are what PLAYER says.
let object = bus.export("/org/mpris/MediaPlayer2", PLAYER, &values)?;
let name = bus.own("org.mpris.MediaPlayer2.capstan", Own::default())?;
object.set("org.mpris.MediaPlayer2.Player", "PlaybackStatus", "Playing".into())?;
```

- `docs/design.md` says what it is for, what can go wrong and what is done about that.
- `crates/probe` is a small tool and an example: `dbus-probe monitor`, `dbus-probe awake 60 "a film"`.
- Moving from Quoin's `crates/dbus`: [docs/from-quoin.md](docs/from-quoin.md).

## Working on it

The gate is `docker compose run --build --rm check`, and planted bugs are `docker compose run --rm prove-checks`.

MIT.
