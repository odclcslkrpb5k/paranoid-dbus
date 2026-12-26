# shellcheck shell=bash
# The planted bugs that tools/plants.txt names. prove-checks runs each one in a copy of the tree.
# shellcheck disable=SC2329 # prove-checks calls each function by its name

bus=crates/dbus/src/bus.rs
message=crates/dbus/src/message.rs
probe=crates/probe/src/main.rs
rule=crates/dbus/src/rule.rs
service=crates/dbus/src/service.rs
value=crates/dbus/src/value.rs

plant_unreviewed_tool() { sed -i -E 's/^(ARG PARANOID_TOOLS_REV=).*/\10000000000000000000000000000000000000000/' Dockerfile; }
plant_inexact_pin() { sed -i 's/^proptest = { version = "=/proptest = { version = "/' Cargo.toml; }
plant_uninherited_dependency() { sed -i 's/^proptest.workspace = true/proptest = "=1.12.0"/' crates/dbus/Cargo.toml; }
plant_forgotten_crate() { sed -i '/^paranoid-dbus$/d' tools/panic-crates.txt; }
plant_member_without_lints() { sed -i '/^\[lints\]/,$d' crates/probe/Cargo.toml; }
plant_hidden_character() { printf '// \342\200\256\n' >> "$probe"; }
plant_unexplained_constant() { printf '\npub const PLANTED: i32 = 12_345;\n' >> "$rule"; }
plant_secret() { printf '// %s%s\n' AKIA ABCDEFGHIJKLMNOP >> "$probe"; }
plant_script_not_executable() { chmod -x tools/deny; }
plant_unformatted() { sed -i 's/^use std::fmt;$/use   std::fmt;/' "$rule"; }
plant_unsafe_block() { printf '\npub fn planted() {\n    unsafe { std::hint::unreachable_unchecked() }\n}\n' >> "$rule"; }
plant_unwrap() { sed -i 's/let of = Type::Entry(Box::new(Type::Text), Box::new(Type::Variant));/let of = Type::parse_all("s").unwrap().remove(0);/' "$value"; }
plant_refused_licence() { sed -i 's/^allow = \["MIT", /allow = [/' deny.toml; }
plant_banned_crate() { sed -i 's/{ crate = "zbus" }/{ crate = "bitflags" }/' deny.toml; }
plant_debug_only() { printf '\n#[cfg(not(debug_assertions))]\ncompile_error!("planted: not in release");\n' >> "$rule"; }
# Only where the tests do not look: they would find it first.
plant_new_panic() { sed -i 's/^    let is_version = start.get(3) == Some(&1);/    assert!(cfg!(debug_assertions) || start.first() != Some(\&77));\n&/' "$message"; }
plant_forged_sender_believed() { sed -i 's/owner(name).is_some_and(|owner| owner == signal.sender)/owner(name).is_some_and(|owner| owner != signal.member)/' "$rule"; }
plant_unasked_signal_heard() { sed -i 's/        if is_wanted {/        if is_wanted || self.shared.takes_files {/' "$bus"; }
plant_owner_never_changes() { sed -i 's/signal.member == "NameOwnerChanged"/signal.member == "NameOwnerChanges"/' "$bus"; }
plant_malformed_name_sent() { sed -i 's/(3, &self.member, names::is_member, Invalid::Member)/(3, \&self.member, names::is_interface, Invalid::Member)/' "$message"; }
plant_mixed_array_sent() { sed -i 's/if parts.iter().any(|part| part.kind() != \*of) {/if parts.iter().all(|part| part.kind() != *of) {/' "$value"; }
plant_values_without_end() { sed -i 's/self.left = self.left.checked_sub(1)?;/self.left = self.left.checked_sub(0)?;/' "$value"; }
plant_name_in_a_head_not_checked() { sed -i 's/(6 | 7, Some(Value::Text(text))) if names::is_bus_name(text) =>/(6 | 7, Some(Value::Text(text))) if !text.is_empty() =>/' "$message"; }
plant_file_of_another_message() { sed -i 's/self.files.drain(..taken);/self.files.drain(..taken.min(1));/' "$message"; }
plant_waits_for_itself() { sed -i 's/self.listener.get() == Some(&thread::current().id())/self.listener.get() == Some(\&thread::current().id()) \&\& self.takes_files/; s/ \&\& self.takes_files/ \&\& !self.takes_files/' "$bus"; }
plant_call_left_without_an_answer() { sed -i 's/^        if !self.is_answered {/        if self.is_answered {/' "$bus"; }
plant_arguments_not_checked() { sed -i 's/if signature_of(&call.body) == method.takes =>/if signature_of(\&call.body) != method.gives =>/' "$service"; }
plant_late_answer_never_given_up() { sed -i 's/waiting.due.is_some_and(|due| due <= now)/waiting.due.is_some_and(|due| due == now)/' "$bus"; }
plant_end_not_told() { sed -i 's/if matches!(waiting.then, Then::Tell(_)) || !thread::panicking() {/if matches!(waiting.then, Then::Tell(_)) || thread::panicking() {/' "$bus"; }
plant_panic_leaves_others_waiting() { sed -i 's/^        self.release();$/        if !thread::panicking() {\n            self.release();\n        }/' "$bus"; }
plant_lost_name_not_told() { sed -i 's/signal.member == "NameLost"/signal.member == "NameLoss"/' "$bus"; }
plant_program_run_by_an_address() { sed -i 's/one.strip_prefix(b"unix:")?/one.split_at_checked(9)?.1/' crates/dbus/src/address.rs; }
