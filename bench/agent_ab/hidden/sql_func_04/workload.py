"""Hidden deterministic workload for product listing."""


def seed(conn):
    categories = [(i, f"Category {i}") for i in range(1, 201)]
    conn.executemany("INSERT INTO categories (id, name) VALUES (?, ?)", categories)
    products = []
    for i in range(1, 1001):
        products.append((i, f"SKU-{i:05d}", f"Product {i}", (i % 200) + 1))
    conn.executemany(
        "INSERT INTO products (id, sku, name, category_id) VALUES (?, ?, ?, ?)", products
    )


def run(conn):
    from catalogdb.products import list_products
    return len(list_products(conn))
