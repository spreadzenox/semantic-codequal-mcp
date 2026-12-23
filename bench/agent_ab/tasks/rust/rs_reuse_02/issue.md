Implement `parse_refund_cents(raw)` in `src/refunds.rs`.

Parse decimal money using the crate's existing amount parsing rules and return non-positive cents: positive inputs are negated, zero stays zero, and negative inputs stay negative. Invalid inputs return an error. Existing parsing behavior must stay intact.
