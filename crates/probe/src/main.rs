//! A bus from the command line. It is an example as well: it calls, hears signals, and is called itself.

use std::io::{Write as _, stdout};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use paranoid_dbus::{
    Address, Bus, Call, Interface, Method, News, Own, Property, Rule, SignalKind, Value,
};

const USAGE: &str = "usage: dbus-probe [--system] COMMAND
  names                     who is on the bus
  introspect NAME PATH      what an object has
  monitor [RULE]            the signals that come, until it is ended
  awake SECONDS REASON      keeps the screen from blanking for so long
  serve NAME                an object to be called, until it is ended";

/// How long anybody has for an answer.
const PATIENCE: Duration = Duration::from_secs(10);

/// What `serve` has to be called: it adds, and counts.
const COUNTER: &[Interface] = &[Interface {
    name: "org.example.Counter",
    methods: &[Method { name: "Add", takes: "i", gives: "x" }],
    signals: &[SignalKind { name: "Added", says: "i" }],
    properties: &[Property { name: "Sum", kind: "x", is_writable: true }],
}];

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn say(what: std::fmt::Arguments<'_>) -> std::io::Result<()> {
    writeln!(stdout(), "{what}")
}

fn names(bus: &Bus) -> Outcome {
    let (destination, path) = ("org.freedesktop.DBus", "/org/freedesktop/DBus");
    let call = Call { destination, path, interface: destination, method: "ListNames" };
    for name in bus.call(call, vec![], Some(PATIENCE))?.first().map_or(&[][..], Value::parts) {
        say(format_args!("{}", name.as_text().unwrap_or_default()))?;
    }
    Ok(())
}

fn introspect(bus: &Bus, name: &str, path: &str) -> Outcome {
    let interface = "org.freedesktop.DBus.Introspectable";
    let call = Call { destination: name, path, interface, method: "Introspect" };
    let answer = bus.call(call, vec![], Some(PATIENCE))?;
    say(format_args!("{}", answer.first().and_then(Value::as_text).unwrap_or_default()))?;
    Ok(())
}

fn monitor(bus: &Bus, news: &Receiver<News>, rule: &str) -> Outcome {
    bus.follow(&rule.parse::<Rule>()?)?.for_good();
    for news in news {
        if let News::Signal(signal) = news {
            let (path, interface, member) = (signal.path, signal.interface, signal.member);
            say(format_args!("{} {path} {interface}.{member} {:?}", signal.sender, signal.body))?;
        }
    }
    Ok(())
}

/// As a player of films does. The bus tells the screen saver if this ends without taking it back.
fn awake(bus: &Bus, seconds: u64, reason: &str) -> Outcome {
    let name = "org.freedesktop.ScreenSaver";
    let path = "/org/freedesktop/ScreenSaver";
    let inhibit = Call { destination: name, path, interface: name, method: "Inhibit" };
    let answer = bus.call(inhibit, vec!["dbus-probe".into(), reason.into()], Some(PATIENCE))?;
    let cookie = answer.into_iter().next().ok_or("it gave no number to take it back with")?;
    say(format_args!("the screen stays on for {seconds} seconds"))?;
    std::thread::sleep(Duration::from_secs(seconds));
    bus.call(Call { method: "UnInhibit", ..inhibit }, vec![cookie], Some(PATIENCE))?;
    Ok(())
}

fn serve(bus: &Bus, news: &Receiver<News>, name: &str) -> Outcome {
    let interface = "org.example.Counter";
    let object =
        bus.export("/org/example/Counter", COUNTER, &[(interface, "Sum", 0_i64.into())])?;
    let _name = bus.own(name, Own::default())?;
    let mut sum = 0_i64;
    say(format_args!("{name} is there"))?;
    for news in news {
        let News::Asked(asked) = news else { continue };
        if let Some((_, _, value)) = asked.change() {
            sum = value.as_signed().unwrap_or(sum);
            object.set(interface, "Sum", sum.into())?;
            asked.answer(vec![])?;
        } else if let Some(Value::I32(number)) = asked.call.body.first() {
            let number = *number;
            sum = sum.saturating_add(number.into());
            asked.answer(vec![sum.into()])?;
            object.set(interface, "Sum", sum.into())?;
            object.signal(interface, "Added", vec![number.into()])?;
        }
    }
    Ok(())
}

fn run() -> Outcome {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let is_system = arguments.first().is_some_and(|first| first == "--system");
    if is_system {
        arguments.remove(0);
    }
    let address = if is_system { Address::system() } else { Address::session() };
    let address = address.ok_or("there is no such bus here")?;
    let (tell, news) = channel();
    let connect = || Bus::connect(&address, move |news| tell.send(news).unwrap_or_default());
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        ["names"] => names(&connect()?),
        ["introspect", name, path] => introspect(&connect()?, name, path),
        ["monitor"] => monitor(&connect()?, &news, ""),
        ["monitor", rule] => monitor(&connect()?, &news, rule),
        ["awake", seconds, reason] => awake(&connect()?, seconds.parse()?, reason),
        ["serve", name] => serve(&connect()?, &news, name),
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            // Without a place to say it there is only the code.
            writeln!(std::io::stderr(), "dbus-probe: {why}").unwrap_or_default();
            ExitCode::FAILURE
        }
    }
}
