# Dependencies

Each is here because writing it ourselves would be worse. `unsafe_code = "forbid"` covers our own crates; the last
column says what each brings of its own.

| Crate | Why | `unsafe` |
| --- | --- | --- |
| `rustix`, `linux-raw-sys` | Files beside a message (`sendmsg`), `poll`, the user's number | Yes: system calls, no libc wrapper |
| `bitflags` | Comes with `rustix` | 2 lines |
| `proptest` and what it needs | Tests only | Not shipped |

Not used, and why (as Quoin found for its own client, 2026-12-22):

- **`zbus`** is written for async programs and brings dozens of packages.
- **`dbus`** is a wrapper around a C library.
