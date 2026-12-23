def run(items, clean):
    for item in items:
        try:
            if item:
                break
            continue
        finally:
            clean(item)
    return items
