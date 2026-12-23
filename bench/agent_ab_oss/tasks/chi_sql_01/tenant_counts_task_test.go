package middleware

import (
	"strings"
	"testing"
)

type memSQLQuerier struct {
	tenants []map[string]any
	items   []map[string]any
}

func (m *memSQLQuerier) Query(q string, args ...any) ([]map[string]any, error) {
	u := strings.ToUpper(q)
	if strings.Contains(u, "JOIN") || strings.Contains(u, "GROUP BY") {
		counts := map[int64]int64{}
		for _, it := range m.items {
			counts[it["tenant_id"].(int64)]++
		}
		out := make([]map[string]any, 0, len(m.tenants))
		for _, tn := range m.tenants {
			id := tn["id"].(int64)
			out = append(out, map[string]any{"id": id, "name": tn["name"], "count": counts[id]})
		}
		return out, nil
	}
	if strings.Contains(u, "FROM TENANTS") {
		return m.tenants, nil
	}
	if strings.Contains(u, "FROM ITEMS") && len(args) == 1 {
		tid := args[0].(int64)
		var c int64
		for _, it := range m.items {
			if it["tenant_id"].(int64) == tid {
				c++
			}
		}
		return []map[string]any{{"count": c}}, nil
	}
	return nil, nil
}

func TestTenantItemCountsTask(t *testing.T) {
	q := &memSQLQuerier{
		tenants: []map[string]any{{"id": int64(1), "name": "a"}, {"id": int64(2), "name": "b"}},
		items:   []map[string]any{{"id": int64(10), "tenant_id": int64(1)}, {"id": int64(11), "tenant_id": int64(1)}},
	}
	got, err := LoadTenantItemCounts(q)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 || got[0].Count != 2 || got[1].Count != 0 {
		t.Fatalf("unexpected: %+v", got)
	}
}
