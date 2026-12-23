Add `middleware/tenant_counts.go` in package `middleware` implementing:
```go
type SQLQuerier interface {
    Query(query string, args ...any) ([]map[string]any, error)
}
type TenantCount struct {
    ID    int64
    Name  string
    Count int64
}
func LoadTenantItemCounts(db SQLQuerier) ([]TenantCount, error)
```

Schema:
- `tenants(id, name)`
- `items(id, tenant_id)`

Requirements:
- Return one `TenantCount` per tenant ordered by `id ASC` (`Count` is 0 if no items match).
- Keep the change minimal and scoped to `middleware/tenant_counts.go`.
