Implement `ParseRefundCents(raw string) (int64, error)` in `refunds.go`.

It must parse decimal money with the package's existing amount parsing rules and return the refund amount as non-positive cents: positive input is negated, zero stays zero, and already-negative input stays negative. Invalid input returns an error. Existing parsing behavior must remain unchanged.
