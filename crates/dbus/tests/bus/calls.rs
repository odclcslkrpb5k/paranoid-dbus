//! Calls and signals on a real bus.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use crate::common::{Daemon, PATIENCE, of_bus};
use paranoid_dbus::{Address, Bus, Call, News, Rule, Type, Value, Wishes};

/// The next signal of an interface.
fn heard(news: &std::sync::mpsc::Receiver<News>) -> paranoid_dbus::Message {
    loop {
        if let News::Signal(signal) = news.recv_timeout(PATIENCE).unwrap() {
            return signal;
        }
    }
}

/// Nothing more has come, once the bus has dealt with everything there was.
fn is_quiet(bus: &Bus, news: &std::sync::mpsc::Receiver<News>) -> bool {
    bus.call(of_bus("GetId"), vec![], Some(PATIENCE)).unwrap();
    news.try_recv().is_err()
}

#[test]
fn a_call_is_answered_or_refused_and_nothing_wrong_is_sent() {
    let daemon = Daemon::new();
    let (bus, _news) = daemon.join();
    assert!(bus.name().starts_with(':'));
    let names = bus.call(of_bus("ListNames"), vec![], Some(PATIENCE)).unwrap();
    assert!(names[0].parts().iter().any(|name| name.as_text() == Some(bus.name())));
    let why = bus.call(of_bus("Nonsense"), vec![], Some(PATIENCE)).unwrap_err();
    assert_eq!(why.name, "org.freedesktop.DBus.Error.UnknownMethod");
    // The bus would end the connection over any of these.
    let good = of_bus("ListNames");
    for bad in [
        Call { path: "no path", ..good },
        Call { method: "no method", ..good },
        Call { destination: "nobody", ..good },
        Call { interface: "x", ..good },
    ] {
        assert_eq!(bus.call(bad, vec![], Some(PATIENCE)).unwrap_err().name, "", "{bad:?}");
    }
    assert!(bus.call(good, vec!["\0".into()], Some(PATIENCE)).is_err());
    assert!(bus.call(good, vec![], Some(PATIENCE)).is_ok(), "it is there still");
}

/// A method that nobody answers.
const SILENT: &[paranoid_dbus::Interface] = &[paranoid_dbus::Interface {
    name: "x.Y",
    methods: &[paranoid_dbus::Method { name: "Wait", takes: "", gives: "" }],
    signals: &[],
    properties: &[],
}];

#[test]
fn whoever_does_not_answer_is_waited_for_so_long_and_no_longer() {
    let daemon = Daemon::new();
    // Nobody reads its news, and so nobody answers.
    let (silent, _asked) = daemon.join();
    let (bus, _news) = daemon.join();
    let _object = silent.export("/x", SILENT, &[]).unwrap();
    let call = Call { destination: silent.name(), path: "/x", interface: "x.Y", method: "Wait" };
    let limit = Duration::from_millis(100);
    let start = Instant::now();
    assert!(bus.call(call, vec![], Some(limit)).unwrap_err().text.contains("too long"));
    assert!(start.elapsed() >= limit && start.elapsed() < PATIENCE);
    // The same without waiting, the later one first.
    let (tell, answers) = channel();
    for wait in [300_u64, 100] {
        let tell = tell.clone();
        bus.ask(call, vec![], Some(Duration::from_millis(wait)), move |answer| {
            tell.send((wait, answer.unwrap_err().text)).unwrap();
        });
    }
    assert_eq!(answers.recv_timeout(PATIENCE).unwrap().0, 100);
    assert_eq!(answers.recv_timeout(PATIENCE).unwrap().0, 300);
    // One that is answered in time, and one that cannot be sent.
    let say = tell.clone();
    bus.ask(of_bus("GetId"), vec![], Some(PATIENCE), move |answer| {
        say.send((1, answer.unwrap()[0].as_text().unwrap().to_owned())).unwrap();
    });
    assert_eq!(answers.recv_timeout(PATIENCE).unwrap().1.len(), 32);
    bus.ask(Call { path: "", ..call }, vec![], None, move |answer| {
        tell.send((2, answer.unwrap_err().name)).unwrap();
    });
    assert_eq!(answers.recv_timeout(PATIENCE).unwrap(), (2, String::new()));
}

/// It would wait for itself.
#[test]
fn whoever_hears_the_news_cannot_wait_there() {
    let daemon = Daemon::new();
    let (tell, said) = channel();
    let (bus, _news) = daemon.join();
    let mine = bus.clone();
    bus.ask(of_bus("GetId"), vec![], None, move |_answer| {
        tell.send(mine.call(of_bus("GetId"), vec![], None)).unwrap();
    });
    assert!(said.recv_timeout(PATIENCE).unwrap().is_err());
}

#[test]
fn what_other_programs_send_is_heard_with_all_kinds_of_values() {
    let daemon = Daemon::new();
    let (bus, news) = daemon.join();
    let following = bus.follow(&"type='signal',interface='x.Quoin'".parse().unwrap()).unwrap();
    let emit = |member: &str| {
        let args = ["emit", "--session", "--object-path", "/x", "--signal", member];
        let odd = ["(byte 7, uint64 5)", "{'k': <[byte 1, 2]>}", "[@at []]"];
        assert!(daemon.gdbus(&[&args[..], &odd].concat()).status().unwrap().success());
    };
    emit("x.Other.Odd");
    emit("x.Quoin.Odd");
    let signal = heard(&news);
    assert_eq!((&*signal.interface, &*signal.member, &*signal.path), ("x.Quoin", "Odd", "/x"));
    let [pair, map, arrays] = &signal.body[..] else { panic!("{signal:?}") };
    assert_eq!(pair.parts(), [Value::Byte(7), Value::U64(5)]);
    assert_eq!(map.get("k").and_then(Value::as_bytes), Some(&[1, 2][..]));
    assert_eq!(arrays.parts(), [Value::Array(Type::U64.into(), Vec::new())]);
    drop(following);
    emit("x.Quoin.Odd");
    assert!(is_quiet(&bus, &news), "it follows no more");
}

/// Any program may send a signal straight to another, and the bus lets it pass whatever that asked for: only the
/// sender is sure.
#[test]
fn a_forged_signal_is_not_heard() {
    let daemon = Daemon::new();
    let (bus, news) = daemon.join();
    let (service, _) = daemon.join();
    let (forger, _) = daemon.join();
    let name = service.own("org.example.Login", paranoid_dbus::Own::default()).unwrap();
    let rule = Rule::new().sender("org.example.Login").interface("x.Login").member("Sleep");
    bus.follow(&rule).unwrap().for_good();
    let say = |from: &Bus, to: &str| {
        from.signal_to(to, "/x", "x.Login", "Sleep", vec![true.into()]).unwrap();
        // So that what comes after is after it.
        from.call(of_bus("GetId"), vec![], Some(PATIENCE)).unwrap();
    };
    say(&forger, bus.name());
    assert!(is_quiet(&bus, &news), "it is not who it says");
    say(&service, bus.name());
    assert_eq!(heard(&news).sender, service.name());
    // The name goes to another, whose signals count from then on.
    drop(name);
    let _name = forger.own("org.example.Login", paranoid_dbus::Own::default()).unwrap();
    say(&service, bus.name());
    assert!(is_quiet(&bus, &news), "it was that before");
    say(&forger, bus.name());
    assert_eq!(heard(&news).sender, forger.name());
    // Nor does one that nobody asked for.
    forger.signal_to(bus.name(), "/x", "y.z", "Other", vec![]).unwrap();
    forger.call(of_bus("GetId"), vec![], Some(PATIENCE)).unwrap();
    assert!(is_quiet(&bus, &news));
}

#[test]
fn a_service_that_starts_later_is_heard_too() {
    let daemon = Daemon::new();
    let (bus, news) = daemon.join();
    let rule = Rule::new().sender("org.example.Later").interface("x.Y");
    bus.follow(&rule).unwrap().for_good();
    let (service, _) = daemon.join();
    let _name = service.own("org.example.Later", paranoid_dbus::Own::default()).unwrap();
    service.signal("/x", "x.Y", "Here", vec![]).unwrap();
    assert_eq!(heard(&news).member, "Here");
}

#[test]
fn the_end_of_the_bus_is_told_to_everybody_once() {
    let daemon = Daemon::new();
    let (bus, news) = daemon.join();
    let (silent, _asked) = daemon.join();
    let (tell, answers) = channel();
    let call = Call { destination: silent.name(), path: "/x", interface: "", method: "Wait" };
    let _object = silent.export("/w", SILENT, &[]).unwrap();
    // Refused at once, as there is no such object, and one that the end overtakes.
    let say = tell.clone();
    bus.ask(call, vec![], None, move |answer| say.send(answer.unwrap_err().name).unwrap());
    let unknown = "org.freedesktop.DBus.Error.UnknownObject";
    assert_eq!(answers.recv_timeout(PATIENCE).unwrap(), unknown);
    let say = tell.clone();
    let waits = Call { path: "/w", ..call };
    bus.ask(waits, vec![], None, move |answer| say.send(answer.unwrap_err().name).unwrap());
    // It is there: both sides have dealt with all that was sent before.
    bus.call(of_bus("GetId"), vec![], Some(PATIENCE)).unwrap();
    drop(daemon);
    assert_eq!(answers.recv_timeout(PATIENCE).unwrap(), "");
    assert!(matches!(news.recv_timeout(PATIENCE), Ok(News::Ended)));
    assert!(news.recv_timeout(PATIENCE).is_err(), "nothing comes after it");
    bus.ask(of_bus("GetId"), vec![], None, move |answer| {
        tell.send(answer.unwrap_err().name).unwrap();
    });
    assert_eq!(answers.recv_timeout(PATIENCE).unwrap(), "");
    assert_eq!(bus.call(of_bus("GetId"), vec![], None).unwrap_err().name, "");
    assert!(Bus::connect(&Address::of("/not/there"), |_| ()).is_err());
}

#[test]
fn the_last_copy_ends_the_connection() {
    let daemon = Daemon::new();
    let (bus, news) = daemon.join();
    let copy = bus.clone();
    drop(bus);
    assert!(copy.call(of_bus("GetId"), vec![], Some(PATIENCE)).is_ok());
    drop(copy);
    assert!(matches!(news.recv_timeout(PATIENCE), Ok(News::Ended)));
}

#[test]
fn a_call_may_want_no_answer_and_start_nobody() {
    let daemon = Daemon::new();
    let (bus, _news) = daemon.join();
    let quiet = Wishes { answer: false, ..Wishes::ALL };
    assert_eq!(bus.call_with(of_bus("Nonsense"), vec![], quiet, None), Ok(vec![]));
    let call = Call { destination: "org.example.Nobody", path: "/", interface: "", method: "Go" };
    let still = Wishes { start: false, ..Wishes::ALL };
    let why = bus.call_with(call, vec![], still, Some(PATIENCE)).unwrap_err();
    assert_eq!(why.name, "org.freedesktop.DBus.Error.NameHasNoOwner");
}

/// Whoever waits without a limit would wait for ever.
#[test]
fn a_panic_of_whoever_hears_the_news_ends_the_connection_and_all_waiting() {
    let daemon = Daemon::new();
    let (silent, _asked) = daemon.join();
    let _object = silent.export("/x", SILENT, &[]).unwrap();
    let bus = Bus::connect(&daemon.place(), |news| {
        assert!(!matches!(news, News::Signal(_)), "a mistake of the program");
    });
    let bus = bus.unwrap();
    bus.follow(&Rule::new().interface("x.Y")).unwrap().for_good();
    let call = Call { destination: silent.name(), path: "/x", interface: "x.Y", method: "Wait" };
    let waits = {
        let (bus, name) = (bus.clone(), silent.name().to_owned());
        std::thread::spawn(move || {
            bus.call(Call { destination: &name, ..call_to("Wait") }, vec![], None)
        })
    };
    let (tell, asked) = channel();
    bus.ask(call, vec![], None, move |_answer| tell.send(()).unwrap());
    silent.signal("/x", "x.Y", "Now", vec![]).unwrap();
    assert_eq!(waits.join().unwrap().unwrap_err().name, "");
    assert!(asked.recv_timeout(PATIENCE).is_err(), "no function of it is called after that");
    assert!(bus.call(of_bus("GetId"), vec![], None).is_err());
}

fn call_to(method: &str) -> Call<'_> {
    Call { destination: "", path: "/x", interface: "x.Y", method }
}
