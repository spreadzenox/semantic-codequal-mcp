package ledgersummary

type Transaction struct {
	ID          int
	Currency    string
	AmountCents int
	Status      string
}

type Summary struct {
	Count      int
	TotalCents int
}

// Summarize aggregates transactions by currency.
func Summarize(txns []Transaction) map[string]Summary {
	result := make(map[string]Summary)
	for _, txn := range txns {
		current := result[txn.Currency]
		current.Count++
		current.TotalCents += txn.AmountCents
		result[txn.Currency] = current
	}
	return result
}

func SummarizeFiltered(txns []Transaction, currency string, includeDeclined bool) (map[string]Summary, error) {
	return nil, nil
}
