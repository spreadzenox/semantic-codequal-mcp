def change(record, value):
    alias = record
    alias.field = value
    return record.field
