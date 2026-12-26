//! What names may look like. The bus ends the connection of whoever sends one that is none, so none is sent.

/// The longest name of any kind, but for a path.
const NAME_MAX: usize = 255;

fn is_letter(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

/// An object's path: `/`, or names after a `/` each.
#[must_use]
pub fn is_path(text: &str) -> bool {
    let is_part = |part: &str| {
        !part.is_empty() && part.bytes().all(|byte| is_letter(byte) || byte.is_ascii_digit())
    };
    text == "/" || text.strip_prefix('/').is_some_and(|rest| rest.split('/').all(is_part))
}

/// The name of a method, a signal or a property.
#[must_use]
pub fn is_member(text: &str) -> bool {
    let rest = |rest: &[u8]| rest.iter().all(|&byte| is_letter(byte) || byte.is_ascii_digit());
    text.len() <= NAME_MAX
        && text
            .as_bytes()
            .split_first()
            .is_some_and(|(&first, more)| is_letter(first) && rest(more))
}

/// The name of an interface, or of an error: at least two parts with a dot between them.
#[must_use]
pub fn is_interface(text: &str) -> bool {
    text.len() <= NAME_MAX && text.contains('.') && text.split('.').all(is_member)
}

/// The name of a program on the bus: one that the bus gave it, such as `:1.7`, or one that it asked for.
#[must_use]
pub fn is_bus_name(text: &str) -> bool {
    let is_part = |part: &str, may_start_with_digit: bool| {
        let mut bytes = part.bytes();
        let is_start = |byte: u8| {
            is_letter(byte) || byte == b'-' || (may_start_with_digit && byte.is_ascii_digit())
        };
        bytes.next().is_some_and(is_start)
            && bytes.all(|byte| is_letter(byte) || byte == b'-' || byte.is_ascii_digit())
    };
    let (rest, is_given) = text.strip_prefix(':').map_or((text, false), |rest| (rest, true));
    text.len() <= NAME_MAX
        && rest.contains('.')
        && rest.split('.').all(|part| is_part(part, is_given))
}

/// Whether the bus gave out this name itself. It is one program's for ever.
#[must_use]
pub fn is_given(name: &str) -> bool {
    name.starts_with(':')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_what_the_specification_says() {
        for good in ["/", "/a", "/org/x_1/2"] {
            assert!(is_path(good), "{good}");
        }
        for bad in ["", "a", "/a/", "//", "/a//b", "/a-b", "/\u{e4}", "/a.b"] {
            assert!(!is_path(bad), "{bad}");
        }
        let long = format!("a.{}", "b".repeat(254));
        for good in ["a.b", "org.freedesktop.DBus", "_.a1"] {
            assert!(is_interface(good), "{good}");
        }
        for bad in ["", "a", ".a", "a.", "a..b", "a.1b", "a.b-c", ":1.2", &long] {
            assert!(!is_interface(bad), "{bad}");
        }
        for good in [":1.2", ":1.a-b", "org.x-y.Z", "a._7"] {
            assert!(is_bus_name(good), "{good}");
        }
        for bad in ["", ":", ":1", "a", "a.1", "1.a", "a b.c", ":1..2", &long] {
            assert!(!is_bus_name(bad), "{bad}");
        }
        assert!(is_member("Get1") && !is_member("1Get") && !is_member("") && !is_member("a.b"));
    }
}
