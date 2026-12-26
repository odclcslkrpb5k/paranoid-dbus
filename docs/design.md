# Design

One D-Bus client for all of the owner's programs (owner, 2026-12-26). It began with Quoin's (`crates/dbus`, 900 lines, calls and
signals); values and messages are read as there.

## What it is for

| Who | What | How |
| --- | --- | --- |
| Quoin | drives, passwords, ejecting (gvfs) | calls, without a limit where the user is asked something; signals |
| Quoin | sleep and networks | `follow` on the system's bus |
| Quoin, any | notifications | `call`; `ActionInvoked` by `follow` |
| Quoin | `org.freedesktop.FileManager1`, to be asked to show a folder | `own`, `export` |
| Capstan | the screen stays on: `ScreenSaver.Inhibit` | `call`; taken back by the end of the connection |
| Capstan | media keys (MPRIS) | `own`, `export` with properties that change |
| Jackstay, paranoid-ui | the tray on Wayland (`StatusNotifierItem`, `dbusmenu`) | `own`, `export`, signals |
| paranoid-ui | disks that are not mounted (UDisks2), in the file dialog | `call` with a user who is asked, `follow` |
| paranoid-ui | screen readers (AT-SPI), a bus of its own | `connect` to another address, many objects |
| any | portals, `login1.Inhibit` | files beside a message |

What it leaves out: other transports than sockets of this machine, being a bus, `ObjectManager` for objects of ours (nobody here
needs it), and reading what others say of their interfaces.

## What can go wrong, and what is done

| Hazard | Control |
| --- | --- |
| A message that is malformed, huge, or deep | Read with limits: 16 MiB, a million values, 64 deep, 32 arrays and 32 structs. Property tests; never a panic |
| We send something malformed, and the bus ends the connection | It is looked at first (`Invalid`), and not sent |
| A forged signal: any program may send one straight to another, whatever that has asked for | Every signal is held against the rules here too, and a sender's name against who has it now |
| A forged answer | It has to come from whoever was called, where that is sure. The bus passes on only answers that somebody waits for |
| Another takes our name | `NameLost`; allowed only if we said so |
| Two threads write at once | One writes a whole message at a time |
| Half a message is out, and then an error | The connection is ended: nothing after it would make sense |
| Whoever hears the news waits for an answer, which would come on the same thread | Refused at once |
| Nobody answers | Every call has a limit, or says that it has none. The end of the connection answers all that wait |
| We do not answer | An `Asked` that is dropped refuses |
| A call to us that is not what we said we take | Refused before the program hears of it |
| An answer of ours that is not what we said | Refused, and whoever asked is told that it failed |
| Too many files, or fewer than the message says | At most 64 a message; what the kernel cut off ends the connection |
| An address that runs a program or leads to another machine (`unixexec`, `tcp`) | Passed over |

## Threads

A connection has one thread. It reads, and calls the function for news; answers for `ask` come on it too. A program with a window
hands the news to its own loop: `move |news| proxy.send(Message::Bus(news))`. An `Asked` may be answered later and from anywhere.
Dropping the last `Bus` ends the connection and, with it, the thread.
