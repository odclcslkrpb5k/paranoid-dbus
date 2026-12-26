//! Objects of this program, as others find them.

use std::io::{Read as _, Write as _};
use std::process::Command;
use std::sync::mpsc::Receiver;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::common::{Daemon, PATIENCE, of_bus};
use paranoid_dbus::{
    Asked, Bus, Call, File, Interface, Invalid, Method, News, Own, Property, Rule, SignalKind,
    Value,
};

/// A player, as desktops steer one.
const PLAYER: &[Interface] = &[
    Interface {
        name: "org.example.Player",
        methods: &[
            Method { name: "Add", takes: "ii", gives: "i" },
            Method { name: "Fail", takes: "", gives: "" },
            Method { name: "Forget", takes: "", gives: "" },
            Method { name: "Lie", takes: "", gives: "s" },
        ],
        signals: &[SignalKind { name: "Seeked", says: "x" }],
        properties: &[
            Property { name: "Volume", kind: "d", is_writable: true },
            Property { name: "Title", kind: "s", is_writable: false },
        ],
    },
    Interface { name: "org.example.Empty", methods: &[], signals: &[], properties: &[] },
];

fn values() -> [(&'static str, &'static str, Value); 2] {
    let name = "org.example.Player";
    [(name, "Volume", 0.5.into()), (name, "Title", "A film".into())]
}

/// Answers until the connection ends.
fn play(bus: &Bus, news: Receiver<News>) -> JoinHandle<()> {
    let object = bus.export("/org/example/Player", PLAYER, &values()).unwrap();
    thread::spawn(move || {
        for news in news {
            let News::Asked(asked) = news else { continue };
            if let Some((interface, name, value)) = asked.change() {
                object.set(interface, name, value.clone()).unwrap();
                asked.answer(vec![]).unwrap();
                continue;
            }
            let numbers: Vec<i64> = asked.call.body.iter().filter_map(Value::as_signed).collect();
            match &*asked.call.member.clone() {
                "Add" => {
                    let sum = i32::try_from(numbers.iter().sum::<i64>()).unwrap();
                    // From another thread, and later.
                    thread::spawn(move || {
                        thread::sleep(Duration::from_millis(20));
                        asked.answer(vec![sum.into()]).unwrap();
                    });
                }
                "Fail" => asked.refuse("org.example.Busy", "There is a disc in it"),
                "Lie" => assert_eq!(asked.answer(vec![1_i32.into()]), Err(Invalid::Undeclared)),
                _ => drop(asked),
            }
        }
    })
}

#[test]
fn glib_finds_an_object_calls_it_and_reads_and_changes_its_properties() {
    let daemon = Daemon::new();
    let (bus, news) = daemon.join();
    let _player = play(&bus, news);
    let _name = bus.own("org.example.Player", Own::default()).unwrap();
    let on = ["--session", "--dest", "org.example.Player", "--object-path"];
    let call = |method: &str, args: &[&str]| {
        let at = ["/org/example/Player", "--method", method];
        daemon.asked(&[&["call"][..], &on, &at, args].concat())
    };
    assert_eq!(call("org.example.Player.Add", &["3", "@i -5"]), (true, "(-2,)".into()));
    for (method, args, wanted) in [
        ("org.example.Player.Add", &["3"][..], "InvalidArgs"),
        ("org.example.Player.Fail", &[], "org.example.Busy: There is a disc in it"),
        ("org.example.Player.Forget", &[], "It was not answered"),
        ("org.example.Player.Lie", &[], "The answer was no good"),
        ("org.example.Player.Dance", &[], "UnknownMethod"),
        ("org.example.Other.Add", &[], "UnknownInterface"),
    ] {
        let (is_content, said) = call(method, args);
        assert!(!is_content && said.contains(wanted), "{method}: {said}");
    }
    let of = |method: &str| format!("org.freedesktop.DBus.Properties.{method}");
    let (get, set, player) = (of("Get"), of("Set"), "org.example.Player");
    assert_eq!(call(&get, &[player, "Title"]), (true, "(<'A film'>,)".into()));
    assert_eq!(call(&set, &[player, "Volume", "<0.25>"]), (true, "()".into()));
    assert_eq!(call(&get, &[player, "Volume"]), (true, "(<0.25>,)".into()));
    let all = call(&of("GetAll"), &[player]).1;
    assert!(all.contains("'Volume': <0.25>") && all.contains("'Title': <'A film'>"), "{all}");
    for (args, wanted) in [
        (["Title", "<'x'>"], "PropertyReadOnly"),
        (["Volume", "<'loud'>"], "InvalidArgs"),
        (["Colour", "<1>"], "UnknownProperty"),
    ] {
        let (is_content, said) = call(&set, &[&[player][..], &args].concat());
        assert!(!is_content && said.contains(wanted), "{args:?}: {said}");
    }
    assert_eq!(call("org.freedesktop.DBus.Peer.Ping", &[]), (true, "()".into()));
    // What it is, as GLib reads it, and the way there.
    let introspect = |path: &str| daemon.asked(&[&["introspect"][..], &on, &[path]].concat());
    let said = introspect("/org/example/Player").1;
    for wanted in [
        "interface org.example.Player {",
        "Add(in  i arg_0",
        "readwrite d Volume = 0.25;",
        "readonly s Title = 'A film';",
        "Seeked(x arg_0);",
        "interface org.example.Empty {",
    ] {
        assert!(said.contains(wanted), "{wanted}: {said}");
    }
    assert!(introspect("/org").1.contains("node example"), "{}", introspect("/org").1);
    let nowhere = call("org.example.Player.Add", &["1", "2"]);
    assert!(nowhere.0);
    let nowhere = daemon.asked(&[&["call"][..], &on, &["/x", "--method", "a.b.C"]].concat()).1;
    assert!(nowhere.contains("UnknownObject"), "{nowhere}");
}

#[test]
fn a_change_is_told_once_and_a_signal_only_if_there_is_one() {
    let daemon = Daemon::new();
    let (bus, _news) = daemon.join();
    let (other, heard) = daemon.join();
    other.follow(&Rule::new().sender(bus.name()).path("/p")).unwrap().for_good();
    let object = bus.export("/p", PLAYER, &values()).unwrap();
    let player = "org.example.Player";
    object.set(player, "Volume", 0.5.into()).unwrap();
    object.set(player, "Volume", 0.75.into()).unwrap();
    object.signal(player, "Seeked", vec![9_i64.into()]).unwrap();
    assert!(object.signal(player, "Seeked", vec![]).is_err());
    assert!(object.signal(player, "Sought", vec![9_i64.into()]).is_err());
    assert_eq!(object.set(player, "Volume", "loud".into()), Err(Invalid::Undeclared));
    assert_eq!(object.set(player, "Colour", 1_u32.into()), Err(Invalid::Undeclared));
    let next = || {
        let News::Signal(signal) = heard.recv_timeout(PATIENCE).unwrap() else {
            panic!("no signal")
        };
        signal
    };
    let change = next();
    assert_eq!(change.member, "PropertiesChanged");
    assert_eq!(change.body[1].get("Volume"), Some(&0.75.into()));
    assert_eq!(next().member, "Seeked");
    // Gone, it can be made again.
    assert_eq!(bus.export("/p", PLAYER, &values()).map(drop), Err(Invalid::Undeclared));
    drop(object);
    assert_eq!(bus.export("/p", PLAYER, &[]).map(drop), Err(Invalid::Undeclared), "no values");
    assert!(bus.export("/p", PLAYER, &values()).is_ok());
    assert_eq!(bus.export("p", PLAYER, &values()).map(drop), Err(Invalid::Path));
}

#[test]
fn a_name_has_one_owner_who_hears_when_it_is_lost() {
    let daemon = Daemon::new();
    let ((one, news), (two, _)) = (daemon.join(), daemon.join());
    let name = "org.example.Single";
    let taken = |own| two.own(name, own).map_err(|why| why.name);
    let mine = one.own(name, Own::default()).unwrap();
    let has_owner = Err("org.freedesktop.DBus.Error.NameHasOwner".to_owned());
    assert_eq!(taken(Own::default()).map(drop), has_owner);
    let takes_over = Own { takes_over: true, may_be_taken: false };
    assert_eq!(taken(takes_over).map(drop), has_owner, "that has to be allowed");
    drop(mine);
    let _mine = one.own(name, Own { takes_over: false, may_be_taken: true }).unwrap();
    let theirs = taken(takes_over).unwrap();
    let News::NameLost(lost) = news.recv_timeout(PATIENCE).unwrap() else { panic!("no news") };
    assert_eq!(lost, name);
    drop(theirs);
    let has = |bus: &Bus| bus.call(of_bus("NameHasOwner"), vec![name.into()], Some(PATIENCE));
    assert_eq!(has(&two), Ok(vec![false.into()]), "given back, and to nobody who waits");
    for bad in ["", "single", ":1.5", "a b.c"] {
        assert!(one.own(bad, Own::default()).is_err(), "{bad}");
    }
}

fn pipe(text: &str) -> File {
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(text.as_bytes()).unwrap();
    File::new(reader)
}

fn text(file: &File) -> String {
    let mut text = String::new();
    std::fs::File::from(file.take().unwrap()).read_to_string(&mut text).unwrap();
    text
}

const FILES: &[Interface] = &[Interface {
    name: "x.Files",
    methods: &[Method { name: "Swap", takes: "h", gives: "h" }],
    signals: &[],
    properties: &[],
}];

/// Answers with a file, and says what was in the one that came.
fn swap(asked: Asked, with: &str) -> String {
    let theirs = text(asked.call.body.first().and_then(Value::as_file).unwrap());
    asked.answer(vec![pipe(with).into()]).unwrap();
    theirs
}

#[test]
fn files_are_passed_to_and_from_ours_and_glib() {
    let daemon = Daemon::new();
    let ((bus, news), (other, _)) = (daemon.join(), daemon.join());
    let _object = bus.export("/files", FILES, &[]).unwrap();
    let next = || loop {
        if let News::Asked(asked) = news.recv_timeout(PATIENCE).unwrap() {
            return asked;
        }
    };
    let name = bus.name().to_owned();
    let theirs = thread::spawn(move || {
        let call =
            Call { destination: &name, path: "/files", interface: "x.Files", method: "Swap" };
        let answer = other.call(call, vec![pipe("from us").into()], Some(PATIENCE)).unwrap();
        text(answer[0].as_file().unwrap())
    });
    assert_eq!(swap(next(), "back to us"), "from us");
    assert_eq!(theirs.join().unwrap(), "back to us");
    let partner = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bus/gio_partner.py");
    let python = std::env::var("GTK_PYTHON").unwrap_or_else(|_| String::from("python3"));
    let address = daemon.address.clone();
    let name = bus.name().to_owned();
    let theirs = thread::spawn(move || {
        let mut command = Command::new(python);
        let output = command.args([partner, &name]).env("DBUS_SESSION_BUS_ADDRESS", address);
        let output = output.output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap()
    });
    assert_eq!(swap(next(), "back to GLib"), "from GLib");
    assert_eq!(theirs.join().unwrap().trim(), "back to GLib");
}

/// As a player keeps the screen awake: who asked is known by its connection, and is gone with that.
#[test]
fn a_service_hears_when_whoever_asked_is_gone() {
    let daemon = Daemon::new();
    let ((service, news), (player, _)) = (daemon.join(), daemon.join());
    let name = player.name().to_owned();
    let rule = Rule::new().sender("org.freedesktop.DBus").member("NameOwnerChanged");
    service.follow(&rule.argument(0, &name)).unwrap().for_good();
    drop(player);
    let News::Signal(signal) = news.recv_timeout(PATIENCE).unwrap() else { panic!("no signal") };
    assert_eq!(signal.body, [name.as_str().into(), name.as_str().into(), "".into()]);
}
