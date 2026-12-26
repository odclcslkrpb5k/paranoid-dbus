# paranoid-dbus

One D-Bus client for the owner's programs. Priorities in order: security, speed, accuracy. It follows the
[Paranoid standard](https://github.com/odclcslkrpb5k/paranoid-typescript) and its Rust appendix.

- `docs/design.md` has what it is for, the hazards and their controls. Update it in the same commit as what changes it.
- `unsafe` is forbidden. Do not propose an exception; find the design without it.
- What comes from the bus is a stranger's. What goes to it is looked at first: the bus ends the connection over a mistake.
- Never call the program's own functions while a lock is held.
- The gate is `docker compose run --build --rm check`. A new check or behaviour worth protecting gets a planted bug.
- A change to what is public says "Breaks:" in its commit: Quoin, Capstan, Jackstay and paranoid-ui use it.
