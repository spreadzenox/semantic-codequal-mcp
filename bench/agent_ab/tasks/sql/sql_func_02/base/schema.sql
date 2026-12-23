CREATE TABLE stock_items (
    id INTEGER PRIMARY KEY,
    warehouse_id INTEGER NOT NULL,
    sku TEXT NOT NULL,
    quantity INTEGER NOT NULL
);

CREATE INDEX idx_stock_warehouse ON stock_items(warehouse_id);
