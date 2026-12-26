//! Messages as bytes: what is written is read as it was, and what is nonsense is refused.

use std::sync::Arc;

use paranoid_dbus::{
    Broken, Decoder, File, Invalid, MESSAGE_MAX, Message, MessageKind, Sent, Type, Value, Wishes,
};
use proptest::prelude::*;

fn message(kind: MessageKind, body: Vec<Value>) -> Message {
    Message {
        kind,
        serial: 7,
        path: "/a/b".into(),
        interface: "i.f".into(),
        member: "M".into(),
        destination: ":1.2".into(),
        sender: ":1.9".into(),
        body,
        wishes: Wishes { answer: false, start: true, ask_user: false },
    }
}

fn signal(body: Vec<Value>) -> Message {
    message(MessageKind::Signal, body)
}

fn odd_values() -> Vec<Value> {
    let entry = |key: &str, value: Value| Value::Entry(Box::new(key.into()), Box::new(value));
    let numbers = Type::Entry(Box::new(Type::Text), Box::new(Type::U64));
    vec![
        Value::Byte(7),
        Value::Struct(vec![u64::MAX.into(), true.into(), Value::I16(-2)]),
        Value::Array(numbers.into(), vec![entry("\u{e4}", 1_u64.into()), entry("", 2_u64.into())]),
        Value::Array(Type::U64.into(), Vec::new()),
        Value::Bytes(b"/media/x\0".to_vec()),
        Value::options([("a", "b".into()), ("c", 0.5.into())]),
        Value::Struct(vec![Value::I32(-1).variant().variant()]),
        Value::path("/"),
        Value::Signature("a{sv}".into()),
    ]
}

#[test]
fn a_message_is_read_as_it_was_written() {
    let error = MessageKind::Error(9, "x.y".to_owned());
    for kind in [MessageKind::Call, MessageKind::Answer(3), error, MessageKind::Signal] {
        let message = message(kind, odd_values());
        let bytes = message.encode().unwrap().bytes;
        for length in 0..bytes.len() {
            assert_eq!(Message::decode(&bytes[..length]), Sent::Incomplete);
        }
        let length = bytes.len();
        let more = [bytes, vec![9; 40]].concat();
        assert_eq!(Message::decode(&more), Sent::Whole(Some(message), length));
    }
}

#[test]
fn what_is_no_message_is_broken_and_not_waited_for() {
    assert_eq!(Message::decode(&[b'x'; 16]), Sent::Broken);
    let mut huge = vec![b'l', 1, 0, 1];
    huge.extend([255; 12]);
    assert_eq!(Message::decode(&huge), Sent::Broken);
    let whole = signal(vec![]).encode().unwrap().bytes;
    for (at, byte, what) in [(3, 2, "version"), (1, 0, "kind"), (8, 0, "number")] {
        let mut wrong = whole.clone();
        wrong[at] = byte;
        assert_eq!(Message::decode(&wrong), Sent::Broken, "{what}");
    }
}

/// Found by fuzzing Quoin's: a path that was sent as a text was taken as one, though it is none.
#[test]
fn what_a_message_says_of_itself_has_the_right_type() {
    let bytes = signal(vec!["no".into()]).encode().unwrap().bytes;
    // Each field is its number, and then a variant: the length of its type's name, and that.
    for (code, was, not) in
        [(1, b'o', b's'), (2, b's', b'o'), (3, b's', b'g'), (7, b's', b'o'), (8, b'g', b's')]
    {
        let at = bytes.windows(4).position(|four| four == [code, 1, was, 0]).unwrap();
        let mut wrong = bytes.clone();
        wrong[at + 2] = not;
        assert_eq!(Message::decode(&wrong), Sent::Broken, "field {code}");
    }
    // Of the right type, and still no name.
    for (name, not) in [(&b"i.f"[..], &b"i-f"[..]), (b":1.9", b":1..")] {
        let at = bytes.windows(name.len()).position(|part| part == name).unwrap();
        let mut wrong = bytes.clone();
        wrong[at..at + name.len()].copy_from_slice(not);
        assert_eq!(Message::decode(&wrong), Sent::Broken);
    }
}

/// From a machine that writes the highest byte first.
#[test]
fn the_other_order_of_bytes_is_read_too() {
    let mut bytes = vec![b'B', 4, 1, 1];
    bytes.extend(12_u32.to_be_bytes());
    bytes.extend(5_u32.to_be_bytes());
    let mut fields = Vec::new();
    for (code, kind, text) in [(1, b'o', "/a"), (2, b's', "i.f"), (3, b's', "M"), (8, b'g', "un")] {
        fields.resize(fields.len().next_multiple_of(8), 0);
        fields.extend([code, 1, kind, 0]);
        if kind == b'g' {
            fields.push(2);
        } else {
            fields.extend(u32::try_from(text.len()).unwrap().to_be_bytes());
        }
        fields.extend(text.as_bytes());
        fields.push(0);
    }
    bytes.extend(u32::try_from(fields.len()).unwrap().to_be_bytes());
    bytes.extend(fields);
    bytes.resize(bytes.len().next_multiple_of(8), 0);
    bytes.extend(0x0102_0304_u32.to_be_bytes());
    bytes.extend((-2_i16).to_be_bytes());
    // Six more than its body has: they are not read as one.
    bytes.extend([0; 6]);
    assert_eq!(Message::decode(&bytes), Sent::Broken);
    bytes[7] = 6;
    let Sent::Whole(Some(message), length) = Message::decode(&bytes) else { panic!("none") };
    assert_eq!(length, bytes.len() - 6);
    assert_eq!(message.body, [Value::U32(0x0102_0304), Value::I16(-2)]);
    assert_eq!((&*message.path, message.serial), ("/a", 5));
}

#[test]
fn a_kind_that_does_not_exist_yet_is_passed_over() {
    let mut first = signal(vec![]).encode().unwrap().bytes;
    first[1] = 9;
    let second = signal(odd_values());
    let mut decoder = Decoder::default();
    // Byte by byte, as slowly as can be.
    for byte in [first, second.encode().unwrap().bytes].concat() {
        assert_eq!(decoder.read(), Ok(None));
        decoder.push(&[byte], []);
    }
    assert_eq!(decoder.read(), Ok(Some(second)));
    assert_eq!(decoder.read(), Ok(None));
    decoder.push(&[0; 16], []);
    assert_eq!(decoder.read(), Err(Broken));
}

#[test]
fn a_file_goes_with_its_own_message() {
    let file = || File::new(std::fs::File::open("/dev/null").unwrap());
    let (one, two, three) = (file(), file(), file());
    let first = signal(vec![one.clone().into(), Value::Struct(vec![two.clone().into()])]);
    let second = signal(vec![Value::from(three.clone()).variant()]);
    let mut decoder = Decoder::default();
    let mut files = Vec::new();
    for message in [&first, &second] {
        let encoded = message.encode().unwrap();
        decoder.push(&encoded.bytes, []);
        files.extend(encoded.files);
    }
    assert_eq!(files, [one, two, three]);
    // No message without all of its files.
    let mut without = Decoder::default();
    without.push(&first.encode().unwrap().bytes, files[..1].to_vec());
    assert_eq!(without.read(), Err(Broken));
    decoder.push(&[], files);
    assert_eq!(decoder.read(), Ok(Some(first)));
    assert_eq!(decoder.read(), Ok(Some(second)));
}

/// The bus ends the connection of whoever sends one of these.
#[test]
fn what_the_bus_would_not_let_pass_is_not_written() {
    let why = |message: Message| message.encode().map(drop).unwrap_err();
    let body = |value: Value| why(signal(vec![value]));
    assert_eq!(body(Value::path("a")), Invalid::Path);
    assert_eq!(body("a\0b".into()), Invalid::Text);
    assert_eq!(body(Value::Signature("z".into())), Invalid::Signature);
    assert_eq!(body(Value::Struct(vec![])), Invalid::Signature);
    let mixed = Value::Array(Type::U32.into(), vec![1_u32.into(), "a".into()]);
    assert_eq!(body(mixed), Invalid::Mixed);
    let deep = (0..70).fold(Value::Byte(1), |value, _| value.variant());
    assert_eq!(body(deep), Invalid::TooDeep);
    let nested =
        (0..33).fold(Value::Byte(1), |value, _| Value::Array(Arc::new(value.kind()), vec![value]));
    assert_eq!(body(nested.variant()), Invalid::Signature);
    assert_eq!(body(Value::Bytes(vec![0; MESSAGE_MAX])), Invalid::TooLong);
    let whole = || signal(vec![]);
    assert_eq!(why(Message { path: "a".into(), ..whole() }), Invalid::Path);
    assert_eq!(why(Message { path: String::new(), ..whole() }), Invalid::Path);
    assert_eq!(why(Message { interface: "a".into(), ..whole() }), Invalid::Interface);
    assert_eq!(why(Message { interface: String::new(), ..whole() }), Invalid::Interface);
    assert_eq!(why(Message { member: "a.b".into(), ..whole() }), Invalid::Member);
    assert_eq!(why(Message { destination: "a".into(), ..whole() }), Invalid::BusName);
    let error = MessageKind::Error(1, "busy".into());
    assert_eq!(why(Message { kind: error, ..whole() }), Invalid::Interface);
}

#[test]
fn signatures_are_types() {
    for good in ["", "y", "a{sv}", "a{oa{sa{sv}}}", "(i(ss))aay", &("a".repeat(32) + "y")] {
        let types = Type::parse_all(good).unwrap();
        assert_eq!(types.iter().map(Type::to_string).collect::<String>(), good);
    }
    let (arrays, structs) = ("a".repeat(33) + "y", "(".repeat(33) + "y" + &")".repeat(33));
    let long = "y".repeat(256);
    for bad in
        ["a", "()", "(", ")", "{sv}", "a{vs}", "a{s}", "a{sss}", "z", &arrays, &structs, &long]
    {
        assert!(Type::parse_all(bad).is_none(), "{bad}");
    }
}

/// Any value whose arrays are of one type, as they have to be.
fn any_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        any::<u8>().prop_map(Value::Byte),
        any::<bool>().prop_map(Value::Bool),
        any::<i16>().prop_map(Value::I16),
        any::<u32>().prop_map(Value::U32),
        any::<i64>().prop_map(Value::I64),
        // Those that aren't numbers differ from themselves.
        (-1e9..1e9).prop_map(Value::Double),
        "[^\0]{0,9}".prop_map(Value::Text),
        "(/[a-z_0-9]{1,3}){1,3}".prop_map(Value::Path),
        prop::collection::vec(any::<u8>(), 0..9).prop_map(Value::Bytes),
    ];
    leaf.prop_recursive(5, 40, 5, |inner| {
        prop_oneof![
            inner.clone().prop_map(Value::variant),
            prop::collection::vec(inner.clone(), 1..4).prop_map(Value::Struct),
            (inner, 0..4_usize).prop_map(|(value, count)| {
                // An array of bytes has a form of its own.
                let value = if value.kind() == Type::Byte { value.variant() } else { value };
                Value::Array(Arc::new(value.kind()), vec![value; count])
            }),
        ]
    })
}

proptest! {
    #[test]
    fn any_message_is_read_again(body in prop::collection::vec(any_value(), 0..4)) {
        let message = signal(body);
        let bytes = message.encode().unwrap().bytes;
        prop_assert_eq!(Message::decode(&bytes), Sent::Whole(Some(message), bytes.len()));
    }

    /// What is read is a message that could have been sent, and is the same when it is written again.
    #[test]
    fn a_damaged_message_is_another_or_none(
        body in prop::collection::vec(any_value(), 0..4),
        damage in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..6),
    ) {
        let mut bytes = signal(body).encode().unwrap().bytes;
        for (at, byte) in damage {
            let at = at.index(bytes.len());
            bytes[at] = byte;
        }
        if let Sent::Whole(Some(message), length) = Message::decode(&bytes) {
            prop_assert!(length <= bytes.len());
            let again = message.encode().unwrap().bytes;
            let Sent::Whole(Some(second), _) = Message::decode(&again) else {
                return Err(TestCaseError::fail("not read again"));
            };
            prop_assert_eq!(second.encode().unwrap().bytes, again);
        }
    }

    #[test]
    fn any_bytes_are_read_without_harm(bytes in prop::collection::vec(any::<u8>(), 0..200)) {
        let mut decoder = Decoder::default();
        decoder.push(&bytes, []);
        while let Ok(Some(_)) = decoder.read() {}
    }
}
