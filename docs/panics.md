# How a release build can still panic

`docs/panic-sites.txt` lists every way, and the gate refuses a new one until it is reviewed and recorded (AD-2). This is the
review of 2026-12-27. The list was sorted by what panics and by what is called there; not every line was traced.

- **Inside the standard library's maps, channels, threads and locks:** its own checks of itself. Our locks are taken so that one
  left by a panic can be taken still.
- **A slice out of range** in `Decoder`: it drops what it has read itself, just before.
- **Overflow of a reference count, or of thread numbers:** there would have to be 2^63 of them.
- **A list too long for memory:** a message has at most 16 MiB and a million values.
- **`dbus-probe`** is an example.

**A panic in the program's own functions,** for news or for an answer, ends the connection. Whoever waits in another thread is told
so, and none of its functions is called after that.

Two million damaged messages, in a release build with its checks for overflow: no panic, and what was read of them was the same when it
was written and read again (`PROPTEST_CASES=2000000 cargo test --release --test messages`).
