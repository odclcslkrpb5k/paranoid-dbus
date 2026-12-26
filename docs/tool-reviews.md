# Reviews of the standard's tools

Nothing is adopted blindly (AD-7): read a tool before its commit is pinned in the Dockerfile, and
the whole change before the pin moves. One section per commit, newest first, each with three
fields: `From:` (the commit before it, or none), `Ran:` and `Found:`. A flaw is reported to the
standard and corrected there; the pin waits.

## 465162c272e82bea3792550a0972091193eecafc

From: none
Ran: read all of it for paranoid-ui (its docs/tool-reviews.md), but for the second half of `constants.rs`; installed them with
`cargo install --locked`; ran each on this tree.
Found: no network use and no `unsafe`. `panic-sites` and `prove-checks` write and delete only under `.cache`, apart from
the two record files they are asked to write.
